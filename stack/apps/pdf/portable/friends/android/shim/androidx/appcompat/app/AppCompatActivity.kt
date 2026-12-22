// Friends' Kotlin half names AppCompatActivity only as the type of the activity Tauri passes to a plugin's onResume and
// onPause, and uses it as a Context there. An app without Tauri (SZ Files) is a ComponentActivity with a platform
// theme, which AppCompat would refuse, so the module that compiles Friends' Kotlin for it names that type
// ComponentActivity instead. That module must not depend on androidx.appcompat; nothing at run time names the class.

package androidx.appcompat.app

typealias AppCompatActivity = androidx.activity.ComponentActivity
