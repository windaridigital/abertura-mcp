cmake_minimum_required(VERSION 3.20)
project(abertura-qt VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 REQUIRED COMPONENTS Core Network)
find_package(Qt6 QUIET OPTIONAL_COMPONENTS Gui Quick Qml)

add_library(abertura-qt STATIC
    include/abertura/AberturaServer.h
    src/AberturaServer.cpp
    src/UiInspector.h
    src/UiInspector.cpp
)
add_library(Abertura::Qt ALIAS abertura-qt)

target_include_directories(abertura-qt PUBLIC
    ${CMAKE_CURRENT_SOURCE_DIR}/include
)
target_link_libraries(abertura-qt PUBLIC
    Qt6::Core
    Qt6::Network
)
if(TARGET Qt6::Gui)
    target_link_libraries(abertura-qt PRIVATE Qt6::Gui)
    target_compile_definitions(abertura-qt PRIVATE ABERTURA_QT_HAS_GUI=1)
endif()
if(TARGET Qt6::Quick)
    target_link_libraries(abertura-qt PRIVATE Qt6::Quick)
    target_compile_definitions(abertura-qt PRIVATE ABERTURA_QT_HAS_QUICK=1)
endif()

option(ABERTURA_QT_BUILD_TESTS "Build offscreen unit tests for libabertura-qt" ON)
if(ABERTURA_QT_BUILD_TESTS AND PROJECT_IS_TOP_LEVEL)
    enable_testing()
    add_executable(test_abertura_server tests/test_abertura_server.cpp)
    target_link_libraries(test_abertura_server PRIVATE Abertura::Qt)
    add_test(NAME test_abertura_server COMMAND test_abertura_server)

    if(TARGET Qt6::Gui AND TARGET Qt6::Quick AND TARGET Qt6::Qml)
        add_executable(test_ui_inspector tests/test_ui_inspector.cpp)
        target_link_libraries(test_ui_inspector PRIVATE Abertura::Qt Qt6::Gui Qt6::Quick Qt6::Qml)
        add_test(NAME test_ui_inspector COMMAND test_ui_inspector)
        set_tests_properties(test_ui_inspector PROPERTIES ENVIRONMENT QT_QPA_PLATFORM=offscreen)
    endif()
endif()
