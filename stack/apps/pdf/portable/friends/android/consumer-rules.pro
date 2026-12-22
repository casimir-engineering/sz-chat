# Friends in an app without Tauri (docs/android-embedding.md), beside the plugin's own rules
# (tauri/android/consumer-rules.pro), which keep its commands and argument classes.
# The library calls the bridge by name and finds the facade's natives by their names.
-keep class app.shenzhen.friends.embed.Bridge { *; }
-keepclasseswithmembernames class app.shenzhen.friends.embed.SZFriendsNative { native <methods>; }
# Commands, activity callbacks and argument classes are found by these annotations, and arguments bind by their
# fields' generic types (List<List<String>>, Map<String, String>).
-keep @interface app.tauri.annotation.**
-keepattributes RuntimeVisibleAnnotations,Signature,InnerClasses,EnclosingMethod
# One Friends per phone (ADR 0030): HomeService finds the embedded core by this name.
-keep class app.shenzhen.friends.embed.HomeCore { public static ** INSTANCE; *; }
