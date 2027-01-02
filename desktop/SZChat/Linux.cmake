# What only the Linux client has. Included by CMakeLists.txt.
include(FetchContent)
find_package(PkgConfig REQUIRED)

# This Linux preview is installed manually and has its own build number.
set(SZCHAT_BUILD 105)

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
