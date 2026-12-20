cmake_minimum_required(VERSION 3.16)
set(PROJECT_VER "0.15.32")
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
idf_build_set_property(MINIMAL_BUILD ON)
project(pico_time_p4)

if(IDF_VERSION_MAJOR LESS 6 OR (IDF_VERSION_MAJOR EQUAL 6 AND IDF_VERSION_MINOR LESS 1))
    message(FATAL_ERROR "ESP32-P4 Time requires ESP-IDF 6.1 or newer. The validated release is v6.1.1.")
endif()

if(P4_PRECISION_PTP AND NOT (IDF_VERSION_MAJOR EQUAL 6 AND IDF_VERSION_MINOR EQUAL 1 AND IDF_VERSION_PATCH EQUAL 1))
    message(FATAL_ERROR "The precision PTP profile requires ESP-IDF 6.1.1")
endif()
