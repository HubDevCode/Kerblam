# Solo per armeabi-v7a: sdl2-sys vede il sistema come "androideabi" e non
# configura CMake per Android (manca ANDROID_NDK, che serve a SDL per
# cpu-features.c). Si usa il toolchain ufficiale dell'NDK.
set(ANDROID_ABI armeabi-v7a)
set(ANDROID_PLATFORM 24)
include("$ENV{ANDROID_NDK_ROOT}/build/cmake/android.toolchain.cmake")
set(CMAKE_C_STANDARD 99)
