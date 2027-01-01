cmake_minimum_required(VERSION 3.25...3.31)
project(SZChat VERSION 0.5.0 LANGUAGES CXX)
set(SZCHAT_BUILD 137)
option(SZCHAT_LOCAL_ONLY "Build the isolated desktop QA client" OFF)
find_package(Qt6 6.5 REQUIRED COMPONENTS Widgets Network Svg)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_AUTORCC ON)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}")

file(GLOB chat_sources CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/Chat*.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/Chat*.h"
    "${CMAKE_CURRENT_SOURCE_DIR}/*.qrc")
add_library(SZChatWidgets OBJECT ${chat_sources} FriendsClient.h)
set_target_properties(SZChatWidgets PROPERTIES AUTOMOC ON)
target_link_libraries(SZChatWidgets PUBLIC Qt6::Widgets Qt6::Network Qt6::Svg)
target_compile_features(SZChatWidgets PUBLIC cxx_std_20)
if(SZCHAT_LOCAL_ONLY)
    target_compile_definitions(SZChatWidgets PUBLIC SZCHAT_LOCAL_ONLY=1)
endif()

include(Media.cmake)
if(WIN32)
    include(Windows.cmake)
endif()

if(WIN32 AND SZCHAT_HELPER_READY)
    # Built before, into the same folder.
    add_custom_target(SZChatHelper)
elseif(WIN32)
    add_custom_target(SZChatHelper
        COMMAND powershell -NoProfile -ExecutionPolicy Bypass -File "${CMAKE_CURRENT_SOURCE_DIR}/helper/build.ps1"
            "${CMAKE_BINARY_DIR}" "${SZCHAT_LOCAL_ONLY}" "${SZCHAT_BUILD}" "${PROJECT_VERSION}" "${SZCHAT_WINDOWS_BITCHAT}"
        BYPRODUCTS "${CMAKE_BINARY_DIR}/szchat-helper.exe"
        VERBATIM USES_TERMINAL)
else()
add_custom_target(SZChatHelper
    COMMAND "${CMAKE_CURRENT_SOURCE_DIR}/helper/build.sh" "${CMAKE_BINARY_DIR}" "${SZCHAT_LOCAL_ONLY}" "${SZCHAT_BUILD}" "${PROJECT_VERSION}"
    BYPRODUCTS "${CMAKE_BINARY_DIR}/szchat-helper"
    VERBATIM USES_TERMINAL)
endif()
add_executable(SZChat MACOSX_BUNDLE main.cpp FriendsClient.cpp)
include(Telegram.cmake)

function(szchat_link target)
    target_link_libraries(${target} PRIVATE SZChatWidgets)
    target_compile_definitions(${target} PRIVATE SZCHAT_VERSION="${PROJECT_VERSION}")
    szchat_telegram(${target})
    if(APPLE)
        target_link_libraries(${target} PRIVATE "-framework ImageIO" "-framework CoreGraphics")
    endif()
endfunction()
szchat_link(SZChat)
add_dependencies(SZChat SZChatHelper)

if(APPLE)
    set(app_id app.shenzhen.szchat)
    if(SZCHAT_LOCAL_ONLY)
        string(APPEND app_id ".local")
    else()
        target_sources(SZChat PRIVATE MacCallAlerts.mm)
        foreach(sound msg_incoming call_incoming)
            set(source "${CMAKE_CURRENT_SOURCE_DIR}/../Telegram/Resources/sounds/${sound}.mp3")
            set(tone "${CMAKE_CURRENT_BINARY_DIR}/${sound}.caf")
            add_custom_command(OUTPUT "${tone}" COMMAND /usr/bin/afconvert -f caff -d LEI16 "${source}" "${tone}"
                DEPENDS "${source}" VERBATIM)
            set_source_files_properties("${tone}" PROPERTIES MACOSX_PACKAGE_LOCATION Resources)
            target_sources(SZChat PRIVATE "${tone}")
        endforeach()
        # The notices that parts of the helper ask for in every copy.
        set(notices "${CMAKE_CURRENT_SOURCE_DIR}/../../stack/apps/pdf/portable/friends/ACKNOWLEDGEMENTS.txt")
        set_source_files_properties("${notices}" PROPERTIES MACOSX_PACKAGE_LOCATION Resources)
        target_sources(SZChat PRIVATE "${notices}")
        set_source_files_properties(MacCallAlerts.mm PROPERTIES COMPILE_OPTIONS "-fobjc-arc")
        set_target_properties(SZChat PROPERTIES OBJCXX_STANDARD 20)
        target_link_libraries(SZChat PRIVATE "-framework AppKit" "-framework UserNotifications")
    endif()
    set_target_properties(SZChat PROPERTIES
        RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/native"
        OUTPUT_NAME "SZ Chat"
        MACOSX_BUNDLE_INFO_PLIST "${CMAKE_CURRENT_SOURCE_DIR}/Info.plist.in"
        MACOSX_BUNDLE_BUNDLE_NAME "SZ Chat"
        MACOSX_BUNDLE_GUI_IDENTIFIER "${app_id}"
        MACOSX_BUNDLE_SHORT_VERSION_STRING "${PROJECT_VERSION}"
        MACOSX_BUNDLE_BUNDLE_VERSION "${SZCHAT_BUILD}")
    add_custom_target(SZChatBundle ALL
        COMMAND "${CMAKE_COMMAND}" -E copy_if_different
            "${CMAKE_BINARY_DIR}/szchat-helper" "$<TARGET_FILE_DIR:SZChat>/szchat-helper"
        DEPENDS SZChat VERBATIM)
elseif(WIN32)
    szchat_windows_app(SZChat)
else()
    set_target_properties(SZChat PROPERTIES OUTPUT_NAME "szchat")
endif()

if(SZCHAT_LOCAL_ONLY AND EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/UiProbe.cpp")
    add_executable(SZChatUiProbe UiProbe.cpp)
    szchat_link(SZChatUiProbe)
endif()

if(SZCHAT_LOCAL_ONLY)
    add_executable(QtDeviceChats EXCLUDE_FROM_ALL tests/QtDeviceChats.cpp FriendsClient.cpp)
    szchat_link(QtDeviceChats)
endif()
include(tests/ChatWindowCalls.cmake)
