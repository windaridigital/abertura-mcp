cmake_minimum_required(VERSION 3.20)
project(abertura-qt VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 REQUIRED COMPONENTS Core Network)

add_library(abertura-qt STATIC
    include/abertura/AberturaServer.h
    src/AberturaServer.cpp
)
add_library(Abertura::Qt ALIAS abertura-qt)

target_include_directories(abertura-qt PUBLIC
    ${CMAKE_CURRENT_SOURCE_DIR}/include
)
target_link_libraries(abertura-qt PUBLIC
    Qt6::Core
    Qt6::Network
)

option(ABERTURA_QT_BUILD_TESTS "Build offscreen unit tests for libabertura-qt" ON)
if(ABERTURA_QT_BUILD_TESTS AND PROJECT_IS_TOP_LEVEL)
    enable_testing()
    add_executable(test_abertura_server tests/test_abertura_server.cpp)
    target_link_libraries(test_abertura_server PRIVATE Abertura::Qt)
    add_test(NAME test_abertura_server COMMAND test_abertura_server)
endif()
