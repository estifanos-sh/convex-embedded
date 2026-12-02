# ML Kit finds its component registrars by reflection on their no-argument constructors, which
# R8's full mode removes from classes it sees constructed nowhere.
-keepclassmembers class * implements com.google.firebase.components.ComponentRegistrar { <init>(); }
-keepclassmembers class com.google.mlkit.** implements com.google.firebase.components.ComponentRegistrar { <init>(); }
