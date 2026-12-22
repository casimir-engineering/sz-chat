// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT
//
// Tauri's Channel (tauri 2.12.5, mobile/android) for an app without Tauri: a Rust callback that a command's arguments
// carry as "__CHANNEL__:<id>" (Args.kt makes one), to which `send` hands JSON.

package app.tauri.plugin

const val CHANNEL_PREFIX = "__CHANNEL__:"

class Channel(val id: Long, private val handler: (data: String) -> Unit) {
    fun send(data: JSObject) {
        handler(data.toString())
    }
}
