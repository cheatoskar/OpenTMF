cmake_minimum_required(VERSION 3.21)

# C shim around ForeverValidator (PhysicsSandbox) as a DLL with a plain C ABI.
# The DLL encapsulates FV and the C++ runtime; Rust links only the import library.
# Build: scripts/build-fv.ps1 or scripts/build-fv.sh.

project(fv_shim LANGUAGES CXX)

set(FV_SOURCE_DIR "" CACHE PATH "ForeverValidator source tree (read only)")
if(NOT FV_SOURCE_DIR OR NOT EXISTS "${FV_SOURCE_DIR}/CMakeLists.txt")
    message(FATAL_ERROR "FV_SOURCE_DIR does not point to a ForeverValidator source tree: '${FV_SOURCE_DIR}'")
endif()

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

# Lean: CPU backends only, no tests/benchmarks/CLI.
set(FOREVERVALIDATOR_BUILD_CLI OFF CACHE BOOL "" FORCE)
set(FOREVERVALIDATOR_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(FOREVERVALIDATOR_BUILD_BENCHMARKS OFF CACHE BOOL "" FORCE)
set(FOREVERVALIDATOR_ENABLE_CUDA OFF CACHE BOOL "" FORCE)
set(FOREVERVALIDATOR_ENABLE_HIP OFF CACHE BOOL "" FORCE)
set(FOREVERVALIDATOR_ENABLE_VULKAN OFF CACHE BOOL "" FORCE)
# FV's GCC-only Release LTO assumes an executable: in a -fPIC shared library its cross-TU always_inline
# calls fail ("function body can be overwritten at link time"). The Windows build (clang-cl) has no IPO either.
set(FOREVERVALIDATOR_ENABLE_RELEASE_IPO OFF CACHE BOOL "" FORCE)

# The FV source tree lies outside this project: give the binary directory explicitly.
add_subdirectory("${FV_SOURCE_DIR}" "${CMAKE_BINARY_DIR}/forevervalidator" EXCLUDE_FROM_ALL)

add_library(fv_shim SHARED
    fv_shim.cpp fv_shim_vehicle.cpp fv_shim_camera.cpp fv_shim_materials.cpp fv_shim_profile.cpp fv_shim_assets.cpp fv_shim_decoded_cache.cpp fv_shim.h
    fv_shim_motion.cpp fv_shim_mesh.cpp fv_shim_portal.cpp fv_shim_portal.h fv_shim_lift.cpp fv_shim_lift.h
    fv_shim_internal.h)
target_include_directories(fv_shim PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}")
# The car model and camera collision use FV internals (pack, solid decoder, CPlugTree).
target_include_directories(fv_shim PRIVATE "${FV_SOURCE_DIR}/src")
target_compile_definitions(fv_shim PRIVATE FV_SHIM_BUILD NOMINMAX)
target_link_libraries(fv_shim PRIVATE
    ForeverValidator::native
    ForeverValidator::core)
if(WIN32)
    target_link_libraries(fv_shim PRIVATE ws2_32 gdi32 crypt32 dbghelp)
endif()
if(MSVC OR CMAKE_CXX_COMPILER_FRONTEND_VARIANT STREQUAL "MSVC")
    target_compile_options(fv_shim PRIVATE /W4 /fp:strict)
else()
    # Same as ForeverValidator's own GCC/Clang flags: no fused multiply-add in physics code.
    target_compile_options(fv_shim PRIVATE -Wall -Wextra -ffp-contract=off)
endif()

install(TARGETS fv_shim
    RUNTIME DESTINATION bin
    ARCHIVE DESTINATION lib
    LIBRARY DESTINATION lib)
install(FILES fv_shim.h DESTINATION include)
