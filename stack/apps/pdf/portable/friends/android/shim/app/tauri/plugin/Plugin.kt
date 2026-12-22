// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT
//
// The part of Tauri's Plugin (tauri 2.12.5, mobile/android) that Friends' Kotlin half uses, for an app without Tauri:
// the lifecycle calls the embedding forwards (app.shenzhen.friends.embed.SZFriends), and starting an activity whose
// result goes to an @ActivityCallback method of the plugin, through PluginManager's launchers.

package app.tauri.plugin

import android.app.Activity
import android.content.Intent
import android.webkit.WebView
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.ActivityCallback

abstract class Plugin(private val activity: Activity) {
    /** Tauri calls it with the app's WebView; an app without one never does (SZFriends.attach does its part). */
    open fun load(webView: WebView) {}

    open fun onNewIntent(intent: Intent) {}

    open fun onPause(activity: AppCompatActivity) {}

    open fun onResume(activity: AppCompatActivity) {}

    open fun onDestroy(activity: AppCompatActivity) {}

    /** Starts `intent`; its result goes to the @ActivityCallback method named `callbackName`, with `invoke`. */
    fun startActivityForResult(invoke: Invoke, intent: Intent, callbackName: String) {
        val callback = javaClass.methods.firstOrNull {
            it.name == callbackName && it.isAnnotationPresent(ActivityCallback::class.java)
        } ?: return invoke.reject("No activity callback named $callbackName")
        try {
            PluginManager.startActivityForResult(intent) { result ->
                try {
                    callback.invoke(this, invoke, result)
                } catch (e: Exception) {
                    invoke.reject(e.cause?.message ?: e.toString())
                }
            }
        } catch (e: Exception) {
            invoke.reject(e.message ?: e.toString())
        }
    }
}
