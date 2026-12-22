# The library's own classes (plugin/): the panel's page calls PanelBridge by its JavaScript interface's method names.
-keepclassmembers class app.shenzhen.friends.plugin.PanelBridge {
    @android.webkit.JavascriptInterface <methods>;
}
