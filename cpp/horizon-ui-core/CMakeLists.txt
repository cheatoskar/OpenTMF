# horizon-ui-core: the plugin UI frame of TM Horizon (menu shell, widgets/panels, toasts, themes, scale rule, fonts).
# Pure C++17 + Dear ImGui 1.91.5; no Direct3D, no Win32, no game. Builds for Windows x86/x64, Linux and Android.
#
#   cmake -S ui-core -B build/ui-core -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build build/ui-core
#   ctest --test-dir build/ui-core            (the tests run where the target runs: not for Android)
#
# Inputs (cache variables, the defaults fit this repo and a vendored copy made by tools/vendor.py):
#   HORIZON_UI_IMGUI_DIR    Dear ImGui 1.91.5 sources. Ignored when the parent project has a target "imgui".
#   HORIZON_UI_ABI_INCLUDE  the folder with horizon_plugin.h and horizon_imgui.h.
cmake_minimum_required(VERSION 3.20)
file(READ ${CMAKE_CURRENT_SOURCE_DIR}/VERSION HORIZON_UI_VERSION)
string(STRIP "${HORIZON_UI_VERSION}" HORIZON_UI_VERSION)
project(horizon_ui_core VERSION ${HORIZON_UI_VERSION} LANGUAGES CXX)

option(HORIZON_UI_TESTS "Build the tests of horizon-ui-core" ${PROJECT_IS_TOP_LEVEL})

if(EXISTS ${CMAKE_CURRENT_SOURCE_DIR}/third_party/imgui/imgui.h)
    set(_imgui_default ${CMAKE_CURRENT_SOURCE_DIR}/third_party/imgui)   # vendored copy (tools/vendor.py)
else()
    set(_imgui_default ${CMAKE_CURRENT_SOURCE_DIR}/../third_party/imgui) # inside horizon-client
endif()
if(EXISTS ${CMAKE_CURRENT_SOURCE_DIR}/abi/horizon_plugin.h)
    set(_abi_default ${CMAKE_CURRENT_SOURCE_DIR}/abi)
else()
    set(_abi_default ${CMAKE_CURRENT_SOURCE_DIR}/../include)
endif()
set(HORIZON_UI_IMGUI_DIR ${_imgui_default} CACHE PATH "Dear ImGui 1.91.5 sources")
set(HORIZON_UI_ABI_INCLUDE ${_abi_default} CACHE PATH "Folder with horizon_plugin.h and horizon_imgui.h")

if(NOT TARGET imgui)
    add_library(imgui STATIC
        ${HORIZON_UI_IMGUI_DIR}/imgui.cpp
        ${HORIZON_UI_IMGUI_DIR}/imgui_draw.cpp
        ${HORIZON_UI_IMGUI_DIR}/imgui_tables.cpp
        ${HORIZON_UI_IMGUI_DIR}/imgui_widgets.cpp)
    target_include_directories(imgui PUBLIC ${HORIZON_UI_IMGUI_DIR})
    target_compile_features(imgui PUBLIC cxx_std_17)
    set_target_properties(imgui PROPERTIES POSITION_INDEPENDENT_CODE ON)
endif()

add_library(horizon_ui_core STATIC
    src/anchor.cpp
    src/panels.cpp
    src/scale.cpp
    src/ui_bar.cpp
    src/ui_menu.cpp
    src/ui_style.cpp
    src/ui_toasts.cpp)
add_library(horizon::ui_core ALIAS horizon_ui_core)
target_include_directories(horizon_ui_core PUBLIC ${CMAKE_CURRENT_SOURCE_DIR}/include ${HORIZON_UI_ABI_INCLUDE})
target_link_libraries(horizon_ui_core PUBLIC imgui)
target_compile_features(horizon_ui_core PUBLIC cxx_std_17)
set_target_properties(horizon_ui_core PROPERTIES POSITION_INDEPENDENT_CODE ON)
if(MSVC)
    target_compile_options(horizon_ui_core PRIVATE /W4 /WX /utf-8)
else()
    # -Wno-*: patterns the MSVC build (/W4 /WX) accepts and gcc/clang name differently; not errors there either
    target_compile_options(horizon_ui_core PRIVATE -Wall -Wextra -Wno-missing-field-initializers -Wno-unused-parameter)
endif()

# The bundled fonts (Barlow: SIL OFL 1.1, Lucide subset: ISC). A host ships them or reads them from here.
set(HORIZON_UI_FONT_DIR ${CMAKE_CURRENT_SOURCE_DIR}/fonts CACHE INTERNAL "horizon-ui-core fonts")

if(HORIZON_UI_TESTS)
    enable_testing()
    add_executable(horizon_ui_core_tests tests/ui_core_tests.cpp)
    target_link_libraries(horizon_ui_core_tests PRIVATE horizon_ui_core)
    target_compile_definitions(horizon_ui_core_tests PRIVATE HORIZON_UI_FONT_DIR="${HORIZON_UI_FONT_DIR}/")
    if(NOT CMAKE_CROSSCOMPILING)
        add_test(NAME horizon_ui_core_tests COMMAND horizon_ui_core_tests)
    endif()
    # include/horizon_ui/otmf_icons.h must match the HZ_ICON_* list (only inside horizon-client: a vendored copy has no tools/)
    if(EXISTS ${CMAKE_CURRENT_SOURCE_DIR}/tools/gen_otmf_icons.py)
        find_package(Python3 QUIET COMPONENTS Interpreter)
        if(Python3_Interpreter_FOUND)
            add_test(NAME otmf_icons_up_to_date COMMAND ${Python3_EXECUTABLE} -I ${CMAKE_CURRENT_SOURCE_DIR}/tools/gen_otmf_icons.py --check)
        endif()
    endif()
endif()
