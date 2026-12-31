# Keep BoltFFI JNI bindings and callback classes intact for JNI_OnLoad.
-keep class com.atlify.lytt.ffi.** { *; }
-keep interface com.atlify.lytt.ffi.** { *; }
-keepattributes *Annotation*,Signature,InnerClasses,EnclosingMethod
