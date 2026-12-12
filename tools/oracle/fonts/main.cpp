// Reference output of the C++ renderer for paperust-fonts and paperust-gfx.
//
//   gfx_oracle fonts DIR   write every built-in font as <name>.epdfont
//   gfx_oracle text DIR    render the text scenarios: <scenario>.pbm (panel-native bits) and metrics.txt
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

const int FONT_IDS[] = {SMALL_FONT_ID, UI_FONT_ID,           READER_FONT_ID_XSMALL,
                        READER_FONT_ID, READER_FONT_ID_MEDIUM, READER_FONT_ID_LARGE};
const char* FONT_NAMES[] = {"small", "ui", "reader_xsmall", "reader_small", "reader_medium", "reader_large"};
const EpdFontFamily::Style STYLES[] = {EpdFontFamily::REGULAR, EpdFontFamily::BOLD, EpdFontFamily::ITALIC,
                                       EpdFontFamily::BOLD_ITALIC};

// Shared with crates/paperust-gfx/tests/text.rs.
const char* SAMPLES[] = {
    "The quick brown fox jumps over the lazy dog 0123456789",
    "Съешь же ещё этих мягких французских булок, да выпей чаю.",
    "Ünïcödé: ñ ç ø å ß — “quotes” … €",
    "Combining: e\xCC\x81 a\xCC\x8A o\xCC\x88 n\xCC\x83",
    "Missing \xE4\xB8\xAD\xE6\x96\x87 and spaces:a\xC2\xA0""b\xE2\x80\x82""c\xE2\x80\x83""d",
    "Broken \xC3 utf8 \xE2\x82 end",
    "\xE0\xB8\xA0\xE0\xB8\xB2\xE0\xB8\xA9\xE0\xB8\xB2\xE0\xB9\x84\xE0\xB8\x97\xE0\xB8\xA2 "
    "\xE0\xB9\x80\xE0\xB8\x81\xE0\xB8\xB5\xE0\xB9\x88\xE0\xB8\xA2\xE0\xB8\xA7 "
    "\xE0\xB8\x9B\xE0\xB8\xB4\xE0\xB9\x88\xE0\xB8\x99 \xE0\xB8\x81\xE0\xB8\xB8\xE0\xB9\x89\xE0\xB8\x87 "
    "\xE0\xB8\x81\xE0\xB9\x88\xE0\xB9\x8C \xE0\xB9\x91\xE0\xB9\x92 Thai",
    "\xD9\x85\xD8\xB1\xD8\xAD\xD8\xA8\xD8\xA7 \xD8\xA8\xD8\xA7\xD9\x84\xD8\xB9\xD8\xA7\xD9\x84\xD9\x85 "
    "(Hello) \xD9\xA1\xD9\xA2\xD9\xA3 \xC2\xAB\xD9\x84\xD8\xA7\xC2\xBB \xD8\xA8\xD9\x8E\xD8\xA7",
    "",
};

bool writePbm(const std::string& path, const papyrix::hal::Display& display) {
  std::ofstream file(path, std::ios::binary);
  file << "P4\n" << display.getDisplayWidth() << ' ' << display.getDisplayHeight() << '\n';
  // PBM: 1 is black. The framebuffer stores 0 as black.
  const size_t size = static_cast<size_t>(display.getDisplayWidthBytes()) * display.getDisplayHeight();
  for (size_t i = 0; i < size; ++i) file.put(static_cast<char>(~display.getFrameBuffer()[i]));
  return static_cast<bool>(file);
}

// Draws every sample with every font, one line each, wrapping around the screen height.
void drawSamples(GfxRenderer& renderer, int startX, bool black) {
  int y = 4;
  for (size_t f = 0; f < 6; ++f) {
    for (const auto style : STYLES) {
      for (const char* sample : SAMPLES) {
        renderer.drawText(FONT_IDS[f], startX, y, sample, black, style);
        y += renderer.getLineHeight(FONT_IDS[f]);
        if (y > renderer.getScreenHeight() - 10) y = -7;
      }
    }
  }
}

int renderText(const std::string& directory) {
  papyrix::hal::Display display;
  GfxRenderer renderer(display);
  renderer.begin();
  screens::initializeFonts(renderer);

  std::ofstream metrics(directory + "/metrics.txt", std::ios::binary);
  for (size_t f = 0; f < 6; ++f) {
    metrics << "font " << FONT_NAMES[f] << " line=" << renderer.getLineHeight(FONT_IDS[f])
            << " ascender=" << renderer.getFontAscenderSize(FONT_IDS[f]) << " space=" << renderer.getSpaceWidth(FONT_IDS[f])
            << '\n';
    for (int s = 0; s < 4; ++s) {
      for (size_t i = 0; i < sizeof(SAMPLES) / sizeof(SAMPLES[0]); ++i) {
        metrics << "width " << FONT_NAMES[f] << ' ' << s << ' ' << i << ' '
                << renderer.getTextWidth(FONT_IDS[f], SAMPLES[i], STYLES[s]) << '\n';
      }
    }
  }

  struct Scenario {
    const char* name;
    GfxRenderer::Orientation orientation;
    GfxRenderer::RenderMode mode;
    int startX;
    bool black;
  };
  const Scenario scenarios[] = {
      {"portrait", GfxRenderer::Portrait, GfxRenderer::BW, 6, true},
      {"landscape_ccw", GfxRenderer::LandscapeCounterClockwise, GfxRenderer::BW, 6, true},
      {"landscape_cw", GfxRenderer::LandscapeClockwise, GfxRenderer::BW, 6, true},
      {"portrait_inverted", GfxRenderer::PortraitInverted, GfxRenderer::BW, 6, true},
      {"portrait_clipped", GfxRenderer::Portrait, GfxRenderer::BW, -37, true},
      {"portrait_white_on_black", GfxRenderer::Portrait, GfxRenderer::BW, 6, false},
      {"portrait_gray_lsb", GfxRenderer::Portrait, GfxRenderer::GRAYSCALE_LSB, 6, true},
      {"portrait_gray_msb", GfxRenderer::Portrait, GfxRenderer::GRAYSCALE_MSB, 6, true},
  };
  for (const auto& scenario : scenarios) {
    const size_t size = static_cast<size_t>(display.getDisplayWidthBytes()) * display.getDisplayHeight();
    // Grayscale passes draw set bits on a cleared (0x00) mask; white-on-black starts from black.
    const bool dark = !scenario.black || scenario.mode != GfxRenderer::BW;
    memset(display.getFrameBuffer(), dark ? 0x00 : 0xFF, size);
    renderer.setOrientation(scenario.orientation);
    renderer.setRenderMode(scenario.mode);
    drawSamples(renderer, scenario.startX, scenario.black);
    if (!writePbm(directory + "/" + scenario.name + ".pbm", display)) return 1;
    std::printf("%s\n", scenario.name);
  }
  return metrics ? 0 : 1;
}

}  // namespace

int main(int argc, char** argv) {
  if (argc != 3) {
    std::fprintf(stderr, "usage: gfx_oracle fonts|text DIR\n");
    return 2;
  }
  const std::string command = argv[1], directory = argv[2];
  if (command == "fonts") {
    for (const auto& font : FONTS) {
      if (!exportFont(directory, font)) return 1;
    }
    return 0;
  }
  if (command == "text") return renderText(directory);
  return 2;
}
