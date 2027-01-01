option(SZCHAT_WINDOWS_BITCHAT "Enable the approved Windows nearby Bitchat transport" OFF)
if(SZCHAT_WINDOWS_BITCHAT)
    target_sources(SZChatWidgets PRIVATE
        windows/bitchat/WindowsBitchat.cpp
        windows/bitchat/WinBitchatRadio.cpp
        windows/bitchat/backend/WinRtCentral.cpp
        windows/bitchat/peripheral/PeripheralBackend.cpp
        windows/bitchat/peripheral/WinRtPeripheralSpec.cpp
        windows/bitchat/peripheral/native/WinRtPeripheralPort.cpp)
    target_include_directories(SZChatWidgets PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
    target_compile_definitions(SZChatWidgets PUBLIC SZCHAT_WINDOWS_BITCHAT=1)
endif()
