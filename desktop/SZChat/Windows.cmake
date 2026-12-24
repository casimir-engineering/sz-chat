# What only the Windows client has. Included by CMakeLists.txt.
add_compile_options(/utf-8 /Zc:preprocessor)
add_compile_definitions(NOMINMAX WIN32_LEAN_AND_MEAN UNICODE _UNICODE)
target_compile_options(SZChatWidgets PUBLIC /utf-8 /Zc:preprocessor)
target_compile_definitions(SZChatWidgets PUBLIC NOMINMAX WIN32_LEAN_AND_MEAN UNICODE _UNICODE)
target_link_libraries(SZChatWidgets PUBLIC user32 shell32 ole32)

function(szchat_windows_app target)
    set_target_properties(${target} PROPERTIES
        WIN32_EXECUTABLE ON
        OUTPUT_NAME "SZ Chat")
endfunction()
