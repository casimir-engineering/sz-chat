set(_td_root "${CMAKE_CURRENT_LIST_DIR}/../Telegram")
set(_td_source "${_td_root}/SourceFiles")
set(_td_resources "${_td_root}/Resources")
find_package(Qt6 REQUIRED COMPONENTS Svg)

add_library(SZChatTelegramUi STATIC
    "${_td_source}/ui/unread_counter_format.cpp"
    "${_td_source}/ui/color_contrast.cpp"
    "${_td_source}/window/window_slide_animation.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/TelegramSlide.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/Sunset.cpp"
    "${_td_source}/ui/color_int_conversion.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/TelegramUi.cpp"
)
target_compile_features(SZChatTelegramUi PUBLIC cxx_std_20)
target_include_directories(SZChatTelegramUi PRIVATE "${CMAKE_CURRENT_LIST_DIR}/Bindings" "${_td_source}")
target_link_libraries(SZChatTelegramUi PUBLIC Qt6::Widgets Qt6::Svg)
target_precompile_headers(SZChatTelegramUi PRIVATE "${CMAKE_CURRENT_LIST_DIR}/DesktopPch.h")

set(_td_files "")
function(szchat_resource file alias)
    set_source_files_properties("${file}" PROPERTIES QT_RESOURCE_ALIAS "${alias}")
    set(_td_files ${_td_files} "${file}" PARENT_SCOPE)
endfunction()

foreach(theme day-blue night)
    set(archive "${_td_resources}/${theme}.tdesktop-theme")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${archive}")
    file(ARCHIVE_EXTRACT INPUT "${archive}" DESTINATION "${CMAKE_CURRENT_BINARY_DIR}/${theme}"
        PATTERNS colors.tdesktop-theme)
    szchat_resource("${CMAKE_CURRENT_BINARY_DIR}/${theme}/colors.tdesktop-theme" "${theme}.palette")
endforeach()

szchat_resource("${CMAKE_CURRENT_LIST_DIR}/launcher.svg" launcher.svg)
szchat_resource("${CMAKE_CURRENT_LIST_DIR}/bitchat.png" bitchat.png)
szchat_resource("${CMAKE_CURRENT_LIST_DIR}/assistant-tools.json" assistant-tools.json)
szchat_resource("${_td_resources}/art/background.tgv" wallpaper.svgz)
# poll_select_check in white, for the style sheet.
szchat_resource("${CMAKE_CURRENT_LIST_DIR}/checked.png" checked.png)
szchat_resource("${CMAKE_CURRENT_LIST_DIR}/partly.png" partly.png)
szchat_resource("${CMAKE_CURRENT_LIST_DIR}/windows/down.png" down.png)
foreach(pair
    send:chat/input_send attach:chat/input_attach search:title_search back:title_back
    menu:dialogs/dialogs_menu scan:menu/qr_code feedback:menu/chat_discuss new:menu/edit addFriends:menu/invite group:menu/groups me:menu/personal devices:menu/devices night:menu/night_mode nearby:chat/filled_location
    check:poll_select_check notifications:settings/notifications settings:menu/settings close:info/info_close user:menu/profile
    sun:menu/header_mode_day moon:menu/header_mode_night
    call:top_bar_call hangup:calls/call_discard microphone:calls/video_mini_mute
    muted:calls/call_record_muted camera:calls/call_camera_active cameraOff:calls/call_camera_muted
    screen:calls/calls_present pinned:dialogs/dialogs_pinned mute:dialogs/dialogs_mute file:menu/file voice:chat/input_record folder:folders/folders_custom archive:archive_userpic viewer:media_fullscreen_to
    sticker:menu/stickers turnLeft:photo_editor/rotate mirror:photo_editor/flip link:menu/link translate:menu/translate bot:menu/bot app:chat/input_bot_keyboard lock:menu/lock record:menu/saved_messages download:history_file_download play:player/player_play pause:player/player_pause delete:menu/delete
    again:settings/reload
    unread:menu/unread unreadFirst:folders/folders_unread waiting:dialogs/dialogs_sending tick:dialogs/dialogs_sent ticks:dialogs/dialogs_received
)
    string(REPLACE ":" ";" item "${pair}")
    list(GET item 0 name)
    list(GET item 1 path)
    szchat_resource("${_td_resources}/icons/${path}@3x.png" "${name}.png")
endforeach()
# The icons that a folder or a group can have as its picture: those of the Android app, as white on black.
file(GLOB _pictures CONFIGURE_DEPENDS "${CMAKE_CURRENT_LIST_DIR}/pictures/*.png")
foreach(file ${_pictures})
    get_filename_component(name "${file}" NAME_WE)
    szchat_resource("${file}" "picture-${name}.png")
endforeach()

# The animals that people choose as their picture, the same as on their other devices.
file(GLOB _animals CONFIGURE_DEPENDS "${CMAKE_CURRENT_LIST_DIR}/animals/*.svg")
foreach(file ${_animals})
    get_filename_component(name "${file}" NAME_WE)
    string(REGEX REPLACE "^0?([0-9]+)-.*" "\\1" number "${name}")
    szchat_resource("${file}" "animal-${number}.svg")
endforeach()

# The licenses shown in the profile: on the Mac of everything in the app, elsewhere of what the library contains.
if(APPLE)
    szchat_resource("${CMAKE_CURRENT_LIST_DIR}/licenses-mac.txt" "notices.txt")
elseif(WIN32)
    szchat_resource("${CMAKE_CURRENT_LIST_DIR}/licenses-windows.txt" "notices.txt")
else()
    szchat_resource("${CMAKE_CURRENT_LIST_DIR}/../../stack/apps/pdf/portable/friends/ACKNOWLEDGEMENTS.txt" "notices.txt")
endif()

if(WIN32 AND SZCHAT_WINDOWS_BITCHAT)
    szchat_resource("${CMAKE_CURRENT_LIST_DIR}/../../stack/apps/pdf/portable/friends/core-rs/BITCHAT-NOTICES.txt"
        "bitchat-notices.txt")
endif()

function(szchat_telegram target)
    target_link_libraries(${target} PRIVATE SZChatTelegramUi)
    qt_add_resources(${target} "${target}_ui" PREFIX "/szchat" FILES ${_td_files})
    if(APPLE AND "${target}" STREQUAL "SZChat")
        set_source_files_properties(Launcher.icns PROPERTIES MACOSX_PACKAGE_LOCATION Resources)
        target_sources(${target} PRIVATE Launcher.icns)
        set_target_properties(${target} PROPERTIES MACOSX_BUNDLE_ICON_FILE Launcher.icns)
    endif()
endfunction()

if(APPLE)
    enable_language(OBJCXX)
    target_sources(SZChatTelegramUi PRIVATE MotionMac.mm)
    set_source_files_properties(MotionMac.mm PROPERTIES SKIP_PRECOMPILE_HEADERS ON)
    target_link_libraries(SZChatTelegramUi PRIVATE "-framework AppKit")
endif()
