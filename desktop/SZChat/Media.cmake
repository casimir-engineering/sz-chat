if(NOT APPLE)
    return()
endif()

enable_language(OBJCXX)
set(_media_arch "${CMAKE_OSX_ARCHITECTURES}")
if(NOT _media_arch)
    set(_media_arch "${CMAKE_SYSTEM_PROCESSOR}")
endif()
set(_media_minimum "${CMAKE_OSX_DEPLOYMENT_TARGET}")
if(NOT _media_minimum OR _media_minimum VERSION_LESS 14.0)
    set(_media_minimum 14.0)
    set(CMAKE_OSX_DEPLOYMENT_TARGET 14.0)
endif()

execute_process(COMMAND xcrun --sdk macosx --show-sdk-path
    OUTPUT_VARIABLE _media_sdk OUTPUT_STRIP_TRAILING_WHITESPACE COMMAND_ERROR_IS_FATAL ANY)
execute_process(COMMAND xcrun --find swiftc
    OUTPUT_VARIABLE _swiftc OUTPUT_STRIP_TRAILING_WHITESPACE COMMAND_ERROR_IS_FATAL ANY)
get_filename_component(_swift_bin "${_swiftc}" DIRECTORY)

set(_shared "${CMAKE_CURRENT_SOURCE_DIR}/../../ios/Friends/Sources")
set(_media_sources
    "${_shared}/VoiceFrames.swift" "${_shared}/VideoFrames.swift"
    "${_shared}/VideoCodec.swift" "${_shared}/VideoTuning.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/ChatMedia.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/ChatMediaCapture.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/ChatMediaAudio.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/ChatMediaScreen.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/ChatTranslator.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/DeviceTranslator.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/ChatListener.swift"
    "${CMAKE_CURRENT_SOURCE_DIR}/DeviceListener.swift")
if(NOT SZCHAT_LOCAL_ONLY)
    list(APPEND _media_sources
        "${_shared}/BitChatBLE.swift"
        "${CMAKE_CURRENT_SOURCE_DIR}/MacMesh.swift"
        "${CMAKE_CURRENT_SOURCE_DIR}/MacUpdate.swift"
        "${CMAKE_CURRENT_SOURCE_DIR}/MacUpdateFeed.swift"
        "${CMAKE_CURRENT_SOURCE_DIR}/MacUpdatePieces.swift"
        "${CMAKE_CURRENT_SOURCE_DIR}/MacUpdateInstall.swift")
    target_sources(SZChatWidgets PRIVATE MacUpdate.mm MacMesh.mm UpdateDifference.cpp UpdateDifference.h)
    # The same one that Qt brings into the app.
    find_path(SZCHAT_ZSTD_HEADERS zstd.h REQUIRED HINTS /opt/homebrew/opt/zstd/include)
    find_library(SZCHAT_ZSTD zstd REQUIRED HINTS /opt/homebrew/opt/zstd/lib)
    set_source_files_properties(UpdateDifference.cpp PROPERTIES INCLUDE_DIRECTORIES "${SZCHAT_ZSTD_HEADERS}")
    target_link_libraries(SZChatWidgets PUBLIC "${SZCHAT_ZSTD}")
    set_source_files_properties(MacUpdate.mm MacMesh.mm PROPERTIES COMPILE_OPTIONS "-fobjc-arc")
    target_compile_definitions(SZChatWidgets PUBLIC SZCHAT_MAC_UPDATES=1 SZCHAT_MAC_MESH=1)
    target_link_libraries(SZChatWidgets PUBLIC "-framework Security" "-framework CoreBluetooth")
endif()
set(_media_lib "${CMAKE_CURRENT_BINARY_DIR}/libSZChatMedia.a")
set(_media_header "${CMAKE_CURRENT_BINARY_DIR}/SZChatMedia-Swift.h")
add_custom_command(OUTPUT "${_media_lib}" "${_media_header}"
    COMMAND "${CMAKE_COMMAND}" -E chdir "${CMAKE_CURRENT_SOURCE_DIR}/.."
        python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
    COMMAND "${_swiftc}" -sdk "${_media_sdk}" -target "${_media_arch}-apple-macosx${_media_minimum}"
        -swift-version 5 -parse-as-library -whole-module-optimization -O -emit-library -static
        -module-name SZChatMedia -emit-objc-header -emit-objc-header-path "${_media_header}"
        ${_media_sources} -o "${_media_lib}"
    WORKING_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}"
    DEPENDS ${_media_sources} VERBATIM)
add_custom_target(SZChatNative DEPENDS "${_media_lib}" "${_media_header}")
add_dependencies(SZChatWidgets SZChatNative)
set_target_properties(SZChatWidgets PROPERTIES OBJCXX_STANDARD 20)
target_sources(SZChatWidgets PRIVATE ChatMedia.mm ChatImageScan.mm ChatLink.mm ChatScreen.mm ChatSecret.mm ChatShare.mm ChatTranslator.mm ChatListener.mm ChatVoice.mm ChatNames.mm)
set_source_files_properties(ChatMedia.mm ChatImageScan.mm ChatLink.mm ChatScreen.mm ChatSecret.mm ChatShare.mm ChatTranslator.mm ChatListener.mm ChatVoice.mm ChatNames.mm PROPERTIES COMPILE_OPTIONS "-fobjc-arc")
target_include_directories(SZChatWidgets PRIVATE "${CMAKE_CURRENT_BINARY_DIR}")
target_link_directories(SZChatWidgets PUBLIC "${_swift_bin}/../lib/swift/macosx" "${_media_sdk}/usr/lib/swift")
target_link_libraries(SZChatWidgets PUBLIC "${_media_lib}"
    "-framework AVFoundation" "-framework AVFAudio" "-framework CoreMedia" "-framework CoreVideo"
    "-framework AppKit" "-framework Vision" "-framework VideoToolbox" "-framework CoreImage" "-framework ScreenCaptureKit"
    "-framework CoreGraphics" "-framework Foundation" "-framework ImageIO"
    "-framework SwiftUI" "-framework Security" "-framework NaturalLanguage" "-framework Speech" "-weak_framework Translation" "-lz")
