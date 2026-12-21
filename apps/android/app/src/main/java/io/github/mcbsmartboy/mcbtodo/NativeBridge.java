package io.github.mcbsmartboy.mcbtodo;

final class NativeBridge {
    static { System.loadLibrary("mcbtodo_mobile"); }

    private NativeBridge() {}

    static native String dispatch(String root, String requestJson);
}
