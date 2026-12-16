package org.cnox.app;

final class NativeBridge {
    static { System.loadLibrary("cnox_android"); }
    static native String configure(String directory, String operation, String payload);
    static native void listen(String directory, ReceiverService receiver);
    static native void stop();
    static native void action(String notification, String button);
}
