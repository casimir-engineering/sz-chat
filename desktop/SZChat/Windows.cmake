# What only the Windows client has. Included by CMakeLists.txt.
include(FetchContent)
include(WindowsBitchat.cmake)

# Windows has a number of its own: it isn't released with every version for the Mac.
set(SZCHAT_BUILD 107)

# Used only to try out an update with a key and a server of one's own: never in a release.
set(SZCHAT_TEST_BUILD "" CACHE STRING "Build number of a trial build")
set(SZCHAT_TEST_UPDATES "" CACHE STRING "Definitions for a trial of the updater")
if(SZCHAT_TEST_BUILD)
    set(SZCHAT_BUILD "${SZCHAT_TEST_BUILD}")
endif()

add_compile_options(/utf-8 /Zc:preprocessor)
add_compile_definitions(NOMINMAX WIN32_LEAN_AND_MEAN UNICODE _UNICODE)
target_compile_options(SZChatWidgets PUBLIC /utf-8 /Zc:preprocessor)
target_compile_definitions(SZChatWidgets PUBLIC NOMINMAX WIN32_LEAN_AND_MEAN UNICODE _UNICODE)

# Reads and writes QR codes. Version 3.2.2. OLD needs nothing besides it; the newer writers would bring one more library along.
set(ZXING_READERS ON CACHE BOOL "" FORCE)
set(ZXING_WRITERS OLD CACHE STRING "" FORCE)
set(ZXING_C_API OFF CACHE BOOL "" FORCE)
set(ZXING_EXAMPLES OFF CACHE BOOL "" FORCE)
set(BUILD_SHARED_LIBS OFF)
FetchContent_Declare(zxing GIT_REPOSITORY https://github.com/zxing-cpp/zxing-cpp.git
    GIT_TAG 16f1d281f280700abb73ea14b16f6af197a98a09 GIT_SUBMODULES "" EXCLUDE_FROM_ALL)
FetchContent_MakeAvailable(zxing)

target_sources(SZChatWidgets PRIVATE WinApp.cpp WinAlerts.cpp WinFiles.cpp WinMedia.cpp WinNames.cpp WinPdf.cpp WinScan.cpp WinScreen.cpp WinSecret.cpp WinVoice.cpp)
# The one that Qt uses itself, to read Office files.
find_package(Qt6 REQUIRED COMPONENTS ZlibPrivate)
target_link_libraries(SZChatWidgets PRIVATE Qt6::ZlibPrivate)
target_link_libraries(SZChatWidgets PUBLIC ZXing::ZXing
    user32 shell32 advapi32 crypt32 wtsapi32 ole32 oleaut32 bcrypt winmm windowscodecs runtimeobject
    shlwapi propsys mfplat mfreadwrite mfuuid wmcodecdspuuid dmoguids strmiids delayimp)
# Some editions of Windows don't have these two. The app still has to start there.
target_link_options(SZChatWidgets PUBLIC /DELAYLOAD:mfplat.dll /DELAYLOAD:mfreadwrite.dll)
set_source_files_properties(ChatFeedback.cpp PROPERTIES COMPILE_DEFINITIONS "SZCHAT_BUILD=${SZCHAT_BUILD}")
if(NOT SZCHAT_LOCAL_ONLY)
    target_sources(SZChatWidgets PRIVATE WinUpdate.cpp WinUpdatePieces.cpp WinUpdatePieces.h UpdateDifference.cpp UpdateDifference.h)
    # Puts an update together from what changed. Version 1.5.7.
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
    set_source_files_properties(WinUpdate.cpp PROPERTIES
        COMPILE_DEFINITIONS "SZCHAT_BUILD=${SZCHAT_BUILD};${SZCHAT_TEST_UPDATES}")
endif()

function(szchat_windows_app target)
    enable_language(RC)
    string(REPLACE "." "," numbers "${PROJECT_VERSION}")
    configure_file(windows/app.rc.in "${CMAKE_CURRENT_BINARY_DIR}/app.rc" @ONLY)
    target_sources(${target} PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/app.rc" windows/app.manifest)
    set_target_properties(${target} PROPERTIES
        WIN32_EXECUTABLE ON
        OUTPUT_NAME "SZ Chat")
endfunction()
