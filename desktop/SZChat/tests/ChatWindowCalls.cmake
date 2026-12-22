if(SZCHAT_LOCAL_ONLY)
    set(_call_ui_sources ${chat_sources})
    list(FILTER _call_ui_sources EXCLUDE REGEX "/ChatMedia[^/]*[.]cpp$")
    add_executable(SZChatWindowCalls EXCLUDE_FROM_ALL
        "${CMAKE_CURRENT_LIST_DIR}/ChatWindowCalls.cpp"
        FriendsClient.h ${_call_ui_sources})
    set_target_properties(SZChatWindowCalls PROPERTIES AUTOMOC ON)
    target_compile_definitions(SZChatWindowCalls PRIVATE SZCHAT_LOCAL_ONLY=1)
    target_compile_features(SZChatWindowCalls PRIVATE cxx_std_20)
    target_link_libraries(SZChatWindowCalls PRIVATE Qt6::Widgets Qt6::Svg)
    szchat_telegram(SZChatWindowCalls)
    add_executable(SZChatRouteIndicators EXCLUDE_FROM_ALL
        "${CMAKE_CURRENT_LIST_DIR}/ChatRouteIndicators.cpp")
    set_target_properties(SZChatRouteIndicators PROPERTIES AUTOMOC ON)
    szchat_link(SZChatRouteIndicators)
endif()
