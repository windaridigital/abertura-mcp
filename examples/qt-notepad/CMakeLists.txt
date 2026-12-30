cmake_minimum_required(VERSION 3.20)
project(abertura-qt-notepad VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 REQUIRED COMPONENTS Core Network Widgets)
add_subdirectory(../../sdks/cpp-qt abertura-qt-build)

add_executable(qt-notepad main.cpp)
target_link_libraries(qt-notepad PRIVATE Qt6::Widgets Abertura::Qt)
