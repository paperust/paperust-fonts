# Host build of the built-in fonts of the C++ firmware with the code they need, to export them
# for paperust-fonts. Configure with -DROOT=<papyrix-reader>.
cmake_minimum_required(VERSION 3.16)
project(paperust_fonts_oracle CXX C)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

file(GLOB LIB_SRC_DIRS LIST_DIRECTORIES true "${ROOT}/lib/*/src")
file(GLOB LIB_INCLUDE_DIRS LIST_DIRECTORIES true "${ROOT}/lib/*/include")
add_executable(fonts_oracle
  main.cpp
  ${ROOT}/tools/screens/Host.cpp
  ${ROOT}/lib/GfxRenderer/src/GfxRenderer.cpp
  ${ROOT}/lib/GfxRenderer/src/Bitmap.cpp
  ${ROOT}/lib/GfxRenderer/src/BitmapHelpers.cpp
  ${ROOT}/lib/GfxRenderer/src/HomeThumbnail.cpp
  ${ROOT}/lib/FsHelpers/src/FsHelpers.cpp
  ${ROOT}/lib/EpdFont/src/EpdFont.cpp
  ${ROOT}/lib/EpdFont/src/EpdFontFamily.cpp
  ${ROOT}/lib/EpdFont/src/StreamingEpdFont.cpp
  ${ROOT}/lib/ExternalFont/src/ExternalFont.cpp
  ${ROOT}/lib/ScriptDetector/src/ScriptDetector.cpp
  ${ROOT}/lib/Utf8/src/Utf8.cpp
  ${ROOT}/lib/ThaiShaper/src/ThaiClusterBuilder.cpp
  ${ROOT}/lib/ThaiShaper/src/ThaiCharacter.cpp
  ${ROOT}/lib/ArabicShaper/src/ArabicShaper.cpp
  ${ROOT}/lib/ArabicShaper/src/ArabicCharacter.cpp
  ${ROOT}/lib/BoardSupport/src/TouchBackend.cpp
  ${ROOT}/lib/BoardSupport/src/TouchTransform.cpp
  ${ROOT}/lib/BoardSupport/src/HardwareIdentity.cpp
  ${ROOT}/lib/BoardSupport/src/BoardProfiles.cpp
  ${ROOT}/test/mocks/platform_stubs.cpp
)
target_compile_definitions(fonts_oracle PRIVATE TEST_BUILD PAPYRIX_TARGET_XTEINK_C3=1 PAPYRIX_VERSION="host-oracle")
target_include_directories(fonts_oracle PRIVATE
  ${ROOT}/tools/screens
  ${ROOT}/lib/GfxRenderer/src
  ${ROOT}/lib/EpdFont/src
  ${ROOT}/lib/ExternalFont/src
  ${ROOT}/lib/ThaiShaper/src
  ${ROOT}/test/mocks
  ${ROOT}/test/common
  ${ROOT}/src
  ${ROOT}/src/core
  ${LIB_SRC_DIRS}
  ${LIB_INCLUDE_DIRS}
)
target_compile_options(fonts_oracle PRIVATE -ffunction-sections -fdata-sections -include Arduino.h)
target_link_options(fonts_oracle PRIVATE -Wl,--gc-sections)

