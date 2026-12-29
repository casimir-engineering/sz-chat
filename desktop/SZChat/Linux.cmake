# What only the Linux client has. Included by CMakeLists.txt.
include(FetchContent)
find_package(PkgConfig REQUIRED)
# There are no modules here, and looking for them needs one more program.
set(CMAKE_CXX_SCAN_FOR_MODULES OFF)

# Linux has a number of its own: it isn't released with every version for the Mac.
set(SZCHAT_BUILD 99)

# Used only to try out an update with a key and a server of one's own: never in a release.
set(SZCHAT_TEST_BUILD "" CACHE STRING "Build number of a trial build")
set(SZCHAT_TEST_UPDATES "" CACHE STRING "Definitions for a trial of the updater")
if(SZCHAT_TEST_BUILD)
    set(SZCHAT_BUILD "${SZCHAT_TEST_BUILD}")
endif()

# Reads and writes QR codes, the same as on Windows.
set(ZXING_READERS ON CACHE BOOL "" FORCE)
set(ZXING_WRITERS OLD CACHE STRING "" FORCE)
set(ZXING_C_API OFF CACHE BOOL "" FORCE)
set(ZXING_EXAMPLES OFF CACHE BOOL "" FORCE)
set(BUILD_SHARED_LIBS OFF)
FetchContent_Declare(zxing GIT_REPOSITORY https://github.com/zxing-cpp/zxing-cpp.git
    GIT_TAG 16f1d281f280700abb73ea14b16f6af197a98a09 GIT_SUBMODULES "" EXCLUDE_FROM_ALL)
FetchContent_MakeAvailable(zxing)
# Microphone and loudspeaker. Version 0.11.25, one header.
FetchContent_Declare(miniaudio GIT_REPOSITORY https://github.com/mackron/miniaudio.git
    GIT_TAG 9634bedb5b5a2ca38c1ee7108a9358a4e233f14d GIT_SHALLOW FALSE SOURCE_SUBDIR none)
FetchContent_MakeAvailable(miniaudio)

find_package(Qt6 REQUIRED COMPONENTS DBus Pdf)
# Voice messages: FFmpeg with only what these need, built by linux/ffmpeg.sh.
set(SZCHAT_FFMPEG "" CACHE PATH "Where linux/ffmpeg.sh put FFmpeg")
set(ENV{PKG_CONFIG_PATH} "${SZCHAT_FFMPEG}/lib/pkgconfig:$ENV{PKG_CONFIG_PATH}")
pkg_check_modules(FFMPEG REQUIRED IMPORTED_TARGET libavformat libavcodec libswresample libavutil)
pkg_check_modules(ECHO REQUIRED IMPORTED_TARGET webrtc-audio-processing)
pkg_check_modules(READER REQUIRED IMPORTED_TARGET tesseract)
pkg_check_modules(CRYPTO REQUIRED IMPORTED_TARGET libcrypto)

target_sources(SZChatWidgets PRIVATE LinuxAlerts.cpp LinuxApp.cpp LinuxCoded.cpp LinuxFiles.cpp LinuxMedia.cpp LinuxNames.cpp
    LinuxPdf.cpp LinuxScan.cpp LinuxScreen.cpp LinuxSecret.cpp LinuxSound.cpp LinuxVoice.cpp)
target_include_directories(SZChatWidgets PRIVATE "${miniaudio_SOURCE_DIR}")
target_link_libraries(SZChatWidgets PUBLIC ZXing::ZXing Qt6::DBus Qt6::Pdf PkgConfig::FFMPEG PkgConfig::ECHO PkgConfig::READER
    PkgConfig::CRYPTO z pthread dl m)
set_source_files_properties(ChatFeedback.cpp PROPERTIES COMPILE_DEFINITIONS "SZCHAT_BUILD=${SZCHAT_BUILD}")
if(NOT SZCHAT_LOCAL_ONLY)
    target_sources(SZChatWidgets PRIVATE LinuxUpdate.cpp LinuxUpdate.h WinUpdate.cpp WinUpdatePieces.cpp WinUpdatePieces.h
        UpdateDifference.cpp UpdateDifference.h)
    # Puts an update together from what changed. Version 1.5.7, the same as on Windows.
    set(ZSTD_BUILD_PROGRAMS OFF)
    set(ZSTD_BUILD_TESTS OFF)
    set(ZSTD_BUILD_SHARED OFF)
    set(ZSTD_BUILD_COMPRESSION OFF)
    set(ZSTD_BUILD_DICTBUILDER OFF)
    set(ZSTD_LEGACY_SUPPORT OFF)
    FetchContent_Declare(zstd GIT_REPOSITORY https://github.com/facebook/zstd.git
        GIT_TAG f8745da6ff1ad1e7bab384bd1f9d742439278e99 SOURCE_SUBDIR build/cmake EXCLUDE_FROM_ALL)
    FetchContent_MakeAvailable(zstd)
    target_link_libraries(SZChatWidgets PRIVATE libzstd_static)
    target_compile_definitions(SZChatWidgets PUBLIC SZCHAT_WIN_UPDATES=1)
    set_source_files_properties(WinUpdate.cpp PROPERTIES COMPILE_DEFINITIONS
        "SZCHAT_BUILD=${SZCHAT_BUILD};SZCHAT_UPDATE_PLATFORM=\"linux-x64\";SZCHAT_UPDATE_EXTENSION=\".AppImage\";${SZCHAT_TEST_UPDATES}")
endif()
