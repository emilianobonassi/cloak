cmake_minimum_required(VERSION 3.20)
project(CloakVoice LANGUAGES C CXX)
get_filename_component(inputs "${CMAKE_CURRENT_SOURCE_DIR}/../../out" ABSOLUTE)
set(WHISPER_SOURCE "${inputs}/whisper-engine" CACHE PATH "whisper.cpp source checkout")
set(WHISPER_MODEL "${inputs}/ggml-base.bin" CACHE FILEPATH "Whisper multilingual base model")

# Build the pinned CPU engine without relying on the build PC's instruction set.
set(CMAKE_POLICY_VERSION_MINIMUM 3.15)
set(CMAKE_POLICY_DEFAULT_CMP0091 NEW)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
set(WHISPER_BUILD_EXAMPLES ON CACHE BOOL "")
foreach(flag BUILD_SHARED_LIBS GGML_OPENMP GGML_CCACHE GGML_NATIVE GGML_SSE42
        GGML_AVX GGML_AVX2 GGML_BMI2 GGML_FMA GGML_F16C)
    set(${flag} OFF CACHE BOOL "")
endforeach()
if(UNIX)
    add_compile_options("-ffile-prefix-map=${WHISPER_SOURCE}=whisper.cpp"
                        "-ffile-prefix-map=${CMAKE_BINARY_DIR}=voice")
endif()
add_subdirectory("${WHISPER_SOURCE}" whisper EXCLUDE_FROM_ALL)

# Upstream opens CON on Windows, which bypasses Cloak's pipe. Send "-of -"
# to the inherited stream on both platforms, leaving the source checkout intact.
file(READ "${WHISPER_SOURCE}/examples/cli/cli.cpp" cli)
foreach(device CON /dev/stdout)
    string(REPLACE "fout = std::ofstream{\"${device}\"};"
        "static_cast<std::ostream &>(fout).rdbuf(std::cout.rdbuf());" cli "${cli}")
endforeach()
file(CONFIGURE OUTPUT cli.cpp CONTENT "#include <iostream>\n${cli}" @ONLY)
set_target_properties(whisper-cli PROPERTIES
    SOURCES "${CMAKE_CURRENT_BINARY_DIR}/cli.cpp" OUTPUT_NAME cloak-transcribe)
if(MSVC)
    target_sources(whisper-cli PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/Voice.manifest")
endif()

install(TARGETS whisper-cli RUNTIME DESTINATION .)
install(FILES "${WHISPER_MODEL}" DESTINATION . RENAME cloak-voice-base.bin)
install(FILES "${WHISPER_SOURCE}/LICENSE" DESTINATION . RENAME LICENSE-whisper.cpp)
install(FILES LICENSE-whisper-model LICENSE-miniaudio LICENSE-stb-vorbis DESTINATION .)
install(FILES README.md DESTINATION . RENAME NOTICE-voice.md)
