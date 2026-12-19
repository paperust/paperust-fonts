//! Fonts read in place from a file, and the glyph cache the faces of a family share.
//!
//! The cache holds, within a budget of bytes given by its owner:
//!
//! - the metrics of the glyphs last used, in slots kept in least-recently-used order and found
//!   through a hash of the face and the glyph identifier;
//! - their bitmaps, in a ring of bytes: a bitmap is appended at the ring's head and stays valid
//!   until the head has gone round once past it, and a bitmap used when it is more than half a
//!   round old is copied to the head again, so the bitmaps in use stay;
//! - kerning cells, in a table indexed by a hash of the face and the two classes.
//!
//! The intervals of a face (its code points) are read into memory when it opens, up to
//! [`MAX_INTERVAL_BYTES`]; a font with more is searched in its file. Nothing is allocated
//! after the cache is made and the faces opened, but for a bitmap larger than the ring.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::epdfont::{FontError, Glyph, Lookup};
use crate::format::{self, ReadAt, Tables, u32_at};

/// A file a font is read from in place. Any `Read + Seek` that can be sent between threads is
/// one, such as `std::fs::File`.
pub trait FontFile: Send {
    /// Fills `buf` from `offset`.
    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
    /// The size of the file.
    fn size(&mut self) -> io::Result<u64>;
}

impl<T: Read + Seek + Send> FontFile for T {
    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(offset))?;
        self.read_exact(buf)
    }

    fn size(&mut self) -> io::Result<u64> {
        self.seek(SeekFrom::End(0))
    }
}

/// The intervals of a face read into memory when they take no more than this; 4 KiB is 341
/// intervals, where the reader faces of the firmware have 79.
pub const MAX_INTERVAL_BYTES: usize = 4096;
/// The smallest budget a cache takes.
pub const MIN_CACHE_BYTES: usize = 4096;
/// The share of the budget for the glyph slots (one in four bytes) and for the kerning cells
/// (one in sixteen); the ring of bitmaps has the rest.
const SLOT_SHARE: usize = 4;
const KERNING_SHARE: usize = 16;
const NONE: u16 = u16::MAX;

/// Counts of the cache's work since it was made or its counts were reset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// Glyph metrics found in the cache, and read from the file.
    pub glyph_hits: u64,
    pub glyph_misses: u64,
    /// Bitmaps found in the ring, and read from the file.
    pub bitmap_hits: u64,
    pub bitmap_misses: u64,
    /// Kerning cells found in the cache, and read from the file.
    pub kerning_hits: u64,
    pub kerning_misses: u64,
    /// Reads of the files, and the bytes they read.
    pub reads: u64,
    pub read_bytes: u64,
}

/// The glyph cache of the faces of a family read from files: cloned, it is the same cache.
#[derive(Clone)]
pub struct GlyphCache {
    inner: Arc<Mutex<Cache>>,
}

impl std::fmt::Debug for GlyphCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cache = self.lock();
        f.debug_struct("GlyphCache").field("faces", &cache.faces.len()).field("bytes", &cache.memory()).finish()
    }
}

impl GlyphCache {
    /// A cache of about `budget` bytes (at least [`MIN_CACHE_BYTES`]): the slots, the ring of
    /// bitmaps and the kerning cells, allocated now. The intervals of the faces come on top.
    pub fn new(budget: usize) -> Self {
        Self { inner: Arc::new(Mutex::new(Cache::new(budget.max(MIN_CACHE_BYTES)))) }
    }

    fn lock(&self) -> MutexGuard<'_, Cache> {
        // A panic while the cache was locked left it consistent: every change is complete
        // before the lock is released or a caller's closure runs.
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The counts of the cache's work.
    pub fn stats(&self) -> CacheStats {
        self.lock().stats
    }

    pub fn reset_stats(&self) {
        self.lock().stats = CacheStats::default();
    }

    /// The bytes the cache holds: its slots, ring and kerning cells, and the intervals of its
    /// faces.
    pub fn memory(&self) -> usize {
        self.lock().memory()
    }

    pub(crate) fn open(&self, mut file: Box<dyn FontFile>) -> Result<(FileFace, Tables), FontError> {
        let mut cache = self.lock();
        if cache.faces.len() >= usize::from(NONE) {
            return Err(FontError::Corrupt);
        }
        let stats = &mut cache.stats;
        let len = file.size().map_err(|error| FontError::Read(error.kind()))?;
        let mut source = Source { file: &mut *file, stats };
        let tables = Tables::parse(&mut source, len)?;
        let intervals = load_intervals(&mut source, &tables)?;
        let face = cache.faces.len();
        cache.faces.push(Face { file, tables, intervals, failed: false });
        Ok((FileFace { cache: self.clone(), face: face as u16 }, tables))
    }
}

/// The intervals of a face in memory, checked as a font in memory is; `None` when they would
/// take more than [`MAX_INTERVAL_BYTES`].
fn load_intervals(source: &mut dyn ReadAt, tables: &Tables) -> Result<Option<Vec<[u32; 3]>>, FontError> {
    let count = tables.intervals().count as usize;
    if count.saturating_mul(12) > MAX_INTERVAL_BYTES {
        return Ok(None);
    }
    let mut intervals = Vec::with_capacity(count);
    let mut record = [0; format::INTERVAL_SIZE as usize];
    let mut previous_last = None;
    for index in 0..tables.intervals().count {
        source.read_at(tables.intervals().at(index), &mut record)?;
        let (first, last, id) = (u32_at(&record, 0), u32_at(&record, 4), u32_at(&record, 8));
        let sorted = first <= last && previous_last.is_none_or(|previous| first > previous);
        let end = u64::from(id) + u64::from(last - first.min(last)) + 1;
        if !sorted || end > u64::from(tables.glyphs().count) {
            return Err(FontError::Corrupt);
        }
        previous_last = Some(last);
        intervals.push([first, last, id]);
    }
    Ok(Some(intervals))
}

/// Reads of a face's file, counted.
struct Source<'f> {
    file: &'f mut dyn FontFile,
    stats: &'f mut CacheStats,
}

impl ReadAt for Source<'_> {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), FontError> {
        self.stats.reads += 1;
        self.stats.read_bytes += buf.len() as u64;
        self.file.read_exact_at(offset, buf).map_err(|error| FontError::Read(error.kind()))
    }
}

/// A face of a [`GlyphCache`].
#[derive(Clone)]
pub(crate) struct FileFace {
    cache: GlyphCache,
    face: u16,
}

impl std::fmt::Debug for FileFace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileFace").field("face", &self.face).finish()
    }
}

impl FileFace {
    pub(crate) fn with_lookup<R>(&self, f: impl FnOnce(&mut dyn Lookup) -> R) -> R {
        let mut cache = self.cache.lock();
        f(&mut Locked { cache: &mut cache, face: self.face })
    }

    pub(crate) fn glyph_by_id(&self, id: u32) -> Option<Glyph> {
        let mut cache = self.cache.lock();
        cache.slot(self.face, id).and_then(|slot| cache.slots[usize::from(slot)].glyph)
    }

    pub(crate) fn failed(&self) -> bool {
        self.cache.lock().faces[usize::from(self.face)].failed
    }

    /// Runs `f` with the face's file, unless a read failed before; a failure now marks it.
    pub(crate) fn with_source<R>(&self, f: impl FnOnce(&mut dyn ReadAt) -> Option<R>) -> Option<R> {
        let mut cache = self.cache.lock();
        let Cache { faces, stats, .. } = &mut *cache;
        let face = &mut faces[usize::from(self.face)];
        if face.failed {
            return None;
        }
        let mut source = Failing { inner: Source { file: &mut *face.file, stats }, failed: &mut face.failed };
        f(&mut source)
    }

    pub(crate) fn name(&self, id: u16) -> Option<String> {
        let tables = self.cache.lock().faces[usize::from(self.face)].tables;
        self.with_source(|source| tables.name(source, id).ok().flatten())
    }
}

/// A source that marks its face failed at the first failed read.
struct Failing<'f> {
    inner: Source<'f>,
    failed: &'f mut bool,
}

impl ReadAt for Failing<'_> {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), FontError> {
        let result = self.inner.read_at(offset, buf);
        if matches!(result, Err(FontError::Read(_))) {
            *self.failed = true;
        }
        result
    }
}

struct Face {
    file: Box<dyn FontFile>,
    tables: Tables,
    intervals: Option<Vec<[u32; 3]>>,
    /// A read failed: the file is no longer read.
    failed: bool,
}

/// The metrics of a glyph of a face, and where its bitmap is in the ring.
#[derive(Clone, Copy)]
struct Slot {
    face: u16,
    id: u32,
    /// `None` for a glyph whose record is damaged.
    glyph: Option<Glyph>,
    /// Where the bitmap starts in the ring, counted from the ring's first byte ever written;
    /// `u64::MAX` for none.
    bitmap_at: u64,
    /// The neighbours in the order of use (`prev` toward the most recent) and the next slot
    /// with the same hash.
    prev: u16,
    next: u16,
    chain: u16,
}

#[derive(Clone, Copy, Default)]
struct KerningCell {
    /// `face + 1`, 0 for an empty cell.
    face: u16,
    left: u8,
    right: u8,
    value: i16,
}

pub(crate) struct Cache {
    faces: Vec<Face>,
    slots: Vec<Slot>,
    capacity: usize,
    buckets: Vec<u16>,
    /// The most and the least recently used slots.
    newest: u16,
    oldest: u16,
    ring: Vec<u8>,
    /// Bytes ever written to the ring; the next bitmap goes at `head % ring.len()`.
    head: u64,
    kerning: Vec<KerningCell>,
    /// The last bitmap larger than the ring, read for one use.
    oversize: Vec<u8>,
    stats: CacheStats,
}

/// Fibonacci hashing: the top bits of the key times 2^32 / φ, an index below `len`, a power
/// of two.
fn hash(key: u32, len: usize) -> usize {
    let bits = len.trailing_zeros();
    if bits == 0 { 0 } else { (key.wrapping_mul(0x9E37_79B1) >> (32 - bits)) as usize }
}

impl Cache {
    fn new(budget: usize) -> Self {
        let slot_size = std::mem::size_of::<Slot>() + 2 * std::mem::size_of::<u16>();
        let capacity = (budget / SLOT_SHARE / slot_size).clamp(16, usize::from(NONE) - 1);
        let buckets = (2 * capacity).next_power_of_two();
        let kerning_cells = (budget / KERNING_SHARE / std::mem::size_of::<KerningCell>()).next_power_of_two() / 2;
        let kerning_cells = kerning_cells.max(16);
        let ring = budget
            .saturating_sub(capacity * std::mem::size_of::<Slot>())
            .saturating_sub(buckets * std::mem::size_of::<u16>())
            .saturating_sub(kerning_cells * std::mem::size_of::<KerningCell>());
        Self {
            faces: Vec::new(),
            slots: Vec::with_capacity(capacity),
            capacity,
            buckets: vec![NONE; buckets],
            newest: NONE,
            oldest: NONE,
            ring: vec![0; ring.max(256)],
            head: 0,
            kerning: vec![KerningCell::default(); kerning_cells],
            oversize: Vec::new(),
            stats: CacheStats::default(),
        }
    }

    fn memory(&self) -> usize {
        self.slots.capacity() * std::mem::size_of::<Slot>()
            + self.buckets.len() * std::mem::size_of::<u16>()
            + self.ring.len()
            + self.kerning.len() * std::mem::size_of::<KerningCell>()
            + self.oversize.capacity()
            + self
                .faces
                .iter()
                .map(|face| face.intervals.as_ref().map_or(0, |list| list.capacity() * 12))
                .sum::<usize>()
    }

    fn bucket(&self, face: u16, id: u32) -> usize {
        hash(id ^ (u32::from(face) << 24), self.buckets.len())
    }

    fn find_slot(&self, face: u16, id: u32) -> Option<u16> {
        let mut index = self.buckets[self.bucket(face, id)];
        while index != NONE {
            let slot = &self.slots[usize::from(index)];
            if slot.face == face && slot.id == id {
                return Some(index);
            }
            index = slot.chain;
        }
        None
    }

    fn unlink(&mut self, index: u16) {
        let Slot { prev, next, .. } = self.slots[usize::from(index)];
        match prev {
            NONE => self.newest = next,
            prev => self.slots[usize::from(prev)].next = next,
        }
        match next {
            NONE => self.oldest = prev,
            next => self.slots[usize::from(next)].prev = prev,
        }
    }

    fn push_newest(&mut self, index: u16) {
        let old = self.newest;
        let slot = &mut self.slots[usize::from(index)];
        slot.prev = NONE;
        slot.next = old;
        match old {
            NONE => self.oldest = index,
            old => self.slots[usize::from(old)].prev = index,
        }
        self.newest = index;
    }

    fn touch(&mut self, index: u16) {
        if self.newest != index {
            self.unlink(index);
            self.push_newest(index);
        }
    }

    /// Takes a slot for a new glyph: an unused one, or the least recently used, which leaves
    /// its hash chain.
    fn take_slot(&mut self, face: u16, id: u32, glyph: Option<Glyph>) -> u16 {
        let index = if self.slots.len() < self.capacity {
            self.slots.push(Slot { face, id, glyph, bitmap_at: u64::MAX, prev: NONE, next: NONE, chain: NONE });
            (self.slots.len() - 1) as u16
        } else {
            let index = self.oldest;
            self.unlink(index);
            let Slot { face: old_face, id: old_id, chain, .. } = self.slots[usize::from(index)];
            let bucket = self.bucket(old_face, old_id);
            if self.buckets[bucket] == index {
                self.buckets[bucket] = chain;
            } else {
                let mut at = self.buckets[bucket];
                while at != NONE {
                    let next = self.slots[usize::from(at)].chain;
                    if next == index {
                        self.slots[usize::from(at)].chain = chain;
                        break;
                    }
                    at = next;
                }
            }
            index
        };
        let bucket = self.bucket(face, id);
        let chain = self.buckets[bucket];
        self.slots[usize::from(index)] = Slot { face, id, glyph, bitmap_at: u64::MAX, prev: NONE, next: NONE, chain };
        self.buckets[bucket] = index;
        self.push_newest(index);
        index
    }

    /// Runs `f` on a face's file unless a read failed before; a failed read marks the face.
    fn read<R>(&mut self, face: u16, f: impl FnOnce(&Tables, &mut dyn ReadAt) -> Result<R, FontError>) -> Option<R> {
        let Cache { faces, stats, .. } = self;
        let face = &mut faces[usize::from(face)];
        if face.failed {
            return None;
        }
        let tables = face.tables;
        let mut source = Failing { inner: Source { file: &mut *face.file, stats }, failed: &mut face.failed };
        f(&tables, &mut source).ok()
    }

    /// The slot of a glyph by its identifier, read from the file when it is not in the cache.
    fn slot(&mut self, face: u16, id: u32) -> Option<u16> {
        if let Some(index) = self.find_slot(face, id) {
            self.stats.glyph_hits += 1;
            self.touch(index);
            return Some(index);
        }
        if id >= self.faces[usize::from(face)].tables.glyphs().count {
            return None;
        }
        self.stats.glyph_misses += 1;
        let glyph = self.read(face, |tables, source| tables.glyph(source, id))?;
        Some(self.take_slot(face, id, glyph))
    }

    fn find(&mut self, face: u16, cp: u32) -> Option<u32> {
        let entry = &self.faces[usize::from(face)];
        match &entry.intervals {
            Some(intervals) => {
                let index = intervals.partition_point(|[_, last, _]| *last < cp);
                let [first, _, id] = *intervals.get(index).filter(|[first, _, _]| *first <= cp)?;
                id.checked_add(cp - first).filter(|id| *id < entry.tables.glyphs().count)
            }
            None => self.read(face, |tables, source| tables.find(source, cp)).flatten(),
        }
    }

    /// Where the next `len` bytes go in the ring: at its head, or at its start when they do
    /// not fit before its end.
    fn allocate(&mut self, len: usize) -> u64 {
        let size = self.ring.len() as u64;
        let room = size - self.head % size;
        if (len as u64) > room {
            self.head += room;
        }
        let start = self.head;
        self.head += len as u64;
        start
    }

    fn intact(&self, start: u64) -> bool {
        start != u64::MAX && self.head <= start + self.ring.len() as u64
    }

    /// The bitmap of the glyph in a slot: from the ring, or read into it.
    fn bitmap(&mut self, face: u16, index: u16, glyph: &Glyph) -> Option<&[u8]> {
        let tables = self.faces[usize::from(face)].tables;
        let (offset, len) = tables.bitmap_range(glyph);
        if u64::from(glyph.data_offset) + len as u64 > u64::from(tables.bitmaps.1) {
            return None;
        }
        let size = self.ring.len() as u64;
        if len as u64 > size {
            // Larger than the ring: read for this use only.
            self.stats.bitmap_misses += 1;
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(len).ok()?;
            bytes.resize(len, 0);
            self.read(face, |_, source| source.read_at(offset, &mut bytes))?;
            self.oversize = bytes;
            return Some(&self.oversize);
        }
        let start = self.slots[usize::from(index)].bitmap_at;
        if self.intact(start) {
            self.stats.bitmap_hits += 1;
            if self.head - start > size / 2 {
                // Old: copied to the head, unless the copy would overwrite it.
                let new = self.allocate(len);
                if new + len as u64 <= start + size {
                    let from = (start % size) as usize;
                    self.ring.copy_within(from..from + len, (new % size) as usize);
                    self.slots[usize::from(index)].bitmap_at = new;
                    let at = (new % size) as usize;
                    return Some(&self.ring[at..at + len]);
                }
                if !self.intact(start) {
                    return self.read_bitmap(face, index, offset, len);
                }
            }
            let at = (start % size) as usize;
            return Some(&self.ring[at..at + len]);
        }
        self.read_bitmap(face, index, offset, len)
    }

    fn read_bitmap(&mut self, face: u16, index: u16, offset: u64, len: usize) -> Option<&[u8]> {
        self.stats.bitmap_misses += 1;
        let size = self.ring.len() as u64;
        let start = self.allocate(len);
        let at = (start % size) as usize;
        // Marked absent until it is read: a failed read leaves no bitmap.
        self.slots[usize::from(index)].bitmap_at = u64::MAX;
        let Cache { faces, stats, ring, .. } = self;
        let entry = &mut faces[usize::from(face)];
        if entry.failed {
            return None;
        }
        let mut source = Failing { inner: Source { file: &mut *entry.file, stats }, failed: &mut entry.failed };
        source.read_at(offset, &mut ring[at..at + len]).ok()?;
        self.slots[usize::from(index)].bitmap_at = start;
        Some(&self.ring[at..at + len])
    }

    fn kerning(&mut self, face: u16, left: u8, right: u8) -> i16 {
        let Some(kerning) = self.faces[usize::from(face)].tables.kerning else { return 0 };
        let Some(at) = kerning.cell(left, right) else { return 0 };
        let key = (u32::from(face) << 16) | (u32::from(left) << 8) | u32::from(right);
        let index = hash(key, self.kerning.len());
        let cell = self.kerning[index];
        if cell.face == face + 1 && cell.left == left && cell.right == right {
            self.stats.kerning_hits += 1;
            return cell.value;
        }
        self.stats.kerning_misses += 1;
        let mut bytes = [0; 2];
        let size = usize::from(kerning.cell_size.get());
        let Some(()) = self.read(face, |_, source| source.read_at(at, &mut bytes[..size])) else { return 0 };
        let value = kerning.decode(&bytes);
        self.kerning[index] = KerningCell { face: face + 1, left, right, value };
        value
    }
}

/// The lookup of a face with the cache locked.
struct Locked<'c> {
    cache: &'c mut Cache,
    face: u16,
}

impl Lookup for Locked<'_> {
    fn glyph(&mut self, cp: u32) -> Option<Glyph> {
        let id = self.cache.find(self.face, cp)?;
        let index = self.cache.slot(self.face, id)?;
        self.cache.slots[usize::from(index)].glyph
    }

    fn kerning(&mut self, left: &Glyph, right: &Glyph) -> i16 {
        self.cache.kerning(self.face, left.kern_left, right.kern_right)
    }

    fn bitmap(&mut self, glyph: &Glyph) -> Option<&[u8]> {
        let index = match self.cache.find_slot(self.face, glyph.id) {
            Some(index) => index,
            None => self.cache.slot(self.face, glyph.id)?,
        };
        // The slot's glyph is the font's: a glyph made up by the caller is not read.
        if self.cache.slots[usize::from(index)].glyph != Some(*glyph) {
            return None;
        }
        self.cache.bitmap(self.face, index, glyph)
    }
}
