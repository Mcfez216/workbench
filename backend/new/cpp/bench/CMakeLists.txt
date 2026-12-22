cmake_minimum_required(VERSION 3.16)
project(@ID@ LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)   # for clangd and clang-tidy

if(NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Release)   # benchmarks are only meaningful optimised
endif()

# Warnings on everywhere. No sanitizers here: a benchmark would measure them.
add_compile_options(-Wall -Wextra -Wpedantic -Wshadow -Wconversion)

add_executable(@ID@ src/main.cpp)
