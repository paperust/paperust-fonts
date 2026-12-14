// The built-in fonts of the C++ firmware, exported for paperust-fonts.
//
//   fonts_oracle DIR   write every built-in font as <name>.epdfont
//
// The export part of tools/oracle/gfx/main.cpp of the firmware repository, which keeps the text
// rendering scenarios.
#include <GfxRenderer.h>
#include <builtinFonts/reader_2b.h>
#include <builtinFonts/reader_bold_2b.h>
#include <builtinFonts/reader_italic_2b.h>
#include <builtinFonts/reader_large_2b.h>
#include <builtinFonts/reader_large_bold_2b.h>
#include <builtinFonts/reader_large_italic_2b.h>
#include <builtinFonts/reader_medium_2b.h>
#include <builtinFonts/reader_medium_bold_2b.h>
#include <builtinFonts/reader_medium_italic_2b.h>
#include <builtinFonts/reader_xsmall_bold_2b.h>
#include <builtinFonts/reader_xsmall_italic_2b.h>
#include <builtinFonts/reader_xsmall_regular_2b.h>
#include <builtinFonts/small14.h>
#include <builtinFonts/ui_12.h>
#include <builtinFonts/ui_bold_12.h>

#include <cstdio>
#include <cstring>
#include <fstream>
#include <string>
#include <vector>

#include "Host.h"
#include "config.h"

namespace {

struct NamedFont {
  const char* name;
  const EpdFontData* data;
};

const NamedFont FONTS[] = {
    {"small", &small14},
    {"ui", &ui_12},
    {"ui_bold", &ui_bold_12},
    {"reader_xsmall", &reader_xsmall_regular_2b},
    {"reader_xsmall_bold", &reader_xsmall_bold_2b},
    {"reader_xsmall_italic", &reader_xsmall_italic_2b},
    {"reader_small", &reader_2b},
    {"reader_small_bold", &reader_bold_2b},
    {"reader_small_italic", &reader_italic_2b},
    {"reader_medium", &reader_medium_2b},
    {"reader_medium_bold", &reader_medium_bold_2b},
    {"reader_medium_italic", &reader_medium_italic_2b},
    {"reader_large", &reader_large_2b},
    {"reader_large_bold", &reader_large_bold_2b},
    {"reader_large_italic", &reader_large_italic_2b},
};

void put16(std::vector<uint8_t>& out, uint16_t value) {
  out.push_back(value & 0xFF);
  out.push_back(value >> 8);
}

void put32(std::vector<uint8_t>& out, uint32_t value) {
  put16(out, value & 0xFFFF);
  put16(out, value >> 16);
}

// Layout of EpdFontLoader: header (16), metrics (18), intervals (12 each), glyphs (14 each), bitmap.
bool exportFont(const std::string& directory, const NamedFont& font) {
  const EpdFontData& data = *font.data;
  uint32_t glyphCount = 0;
  for (uint32_t i = 0; i < data.intervalCount; ++i) {
    const auto& interval = data.intervals[i];
    const uint32_t end = interval.offset + (interval.last - interval.first + 1);
    if (end > glyphCount) glyphCount = end;
  }
  uint32_t bitmapSize = 0;
  for (uint32_t i = 0; i < glyphCount; ++i) {
    const uint32_t end = data.glyph[i].dataOffset + data.glyph[i].dataLength;
    if (end > bitmapSize) bitmapSize = end;
  }

  std::vector<uint8_t> out;
  put32(out, 0x46445045);
  put16(out, 1);
  put16(out, data.is2Bit ? 1 : 0);
  for (int i = 0; i < 8; ++i) out.push_back(0);
  out.push_back(data.advanceY);
  out.push_back(0);
  put16(out, static_cast<uint16_t>(static_cast<int16_t>(data.ascender)));
  put16(out, static_cast<uint16_t>(static_cast<int16_t>(data.descender)));
  put32(out, data.intervalCount);
  put32(out, glyphCount);
  put32(out, bitmapSize);
  for (uint32_t i = 0; i < data.intervalCount; ++i) {
    put32(out, data.intervals[i].first);
    put32(out, data.intervals[i].last);
    put32(out, data.intervals[i].offset);
  }
  for (uint32_t i = 0; i < glyphCount; ++i) {
    const EpdGlyph& glyph = data.glyph[i];
    out.push_back(glyph.width);
    out.push_back(glyph.height);
    out.push_back(glyph.advanceX);
    out.push_back(0);
    put16(out, static_cast<uint16_t>(glyph.left));
    put16(out, static_cast<uint16_t>(glyph.top));
    put16(out, glyph.dataLength);
    put32(out, glyph.dataOffset);
  }
  out.insert(out.end(), data.bitmap, data.bitmap + bitmapSize);

  std::ofstream file(directory + "/" + font.name + ".epdfont", std::ios::binary);
  file.write(reinterpret_cast<const char*>(out.data()), static_cast<std::streamsize>(out.size()));
  std::printf("%s: %u intervals, %u glyphs, %u bitmap bytes, %zu file bytes\n", font.name, data.intervalCount,
              glyphCount, bitmapSize, out.size());
  return static_cast<bool>(file);
}

}  // namespace

int main(int argc, char** argv) {
  if (argc != 2) {
    std::fprintf(stderr, "usage: fonts_oracle DIR\n");
    return 2;
  }
  for (const auto& font : FONTS) {
    if (!exportFont(argv[1], font)) return 1;
  }
  return 0;
}
