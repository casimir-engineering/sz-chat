cmake_minimum_required(VERSION 3.22)
project(szupdate C)
# Only the decoder of zstd 1.5.7 (BSD, see zstd/LICENSE), for updates that hold just what changed. "zstd" is a plain copy.
file(GLOB zstd zstd/common/*.c zstd/decompress/*.c)
add_library(szupdate SHARED update.c ${zstd})
target_compile_definitions(szupdate PRIVATE ZSTD_DISABLE_ASM ZSTD_LEGACY_SUPPORT=0 ZSTD_TRACE=0 ZSTD_STRIP_ERROR_STRINGS
    "ZSTDLIB_VISIBLE=__attribute__((visibility(\"hidden\")))" "ZSTDERRORLIB_VISIBLE=__attribute__((visibility(\"hidden\")))")
target_compile_options(szupdate PRIVATE -O2 -fvisibility=hidden -ffunction-sections -fdata-sections)
target_link_options(szupdate PRIVATE -Wl,--gc-sections -Wl,-z,max-page-size=16384)
