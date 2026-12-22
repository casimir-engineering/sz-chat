// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT
//
// Tauri's Invoke (tauri 2.12.5, mobile/android) for an app without Tauri: one command's arguments, and its answer.
// Arguments bind to an @InvokeArg class by reflection (Args.kt) instead of Jackson, so the app carries no JSON library.
// The first resolve or reject answers; any later one is ignored, as Rust stopped waiting.

package app.tauri.plugin

class Invoke(
    val command: String,
    private val argsJson: String,
    /** The channel a command's arguments name by id. */
    private val channel: (Long) -> Channel,
    /** The resolved JSON, or the rejection's message. */
    private val answer: (resolved: String?, rejected: String?) -> Unit
) {
    fun getRawArgs(): String = argsJson

    fun getArgs(): JSObject = JSObject(argsJson)

    fun <T> parseArgs(cls: Class<T>): T = Args.parse(argsJson, cls, channel)

    fun resolve(data: JSObject?) {
        answer((data ?: JSObject()).toString(), null)
    }

    fun resolve() {
        answer("null", null)
    }

    fun reject(msg: String?, code: String?, ex: Exception?, data: JSObject?) {
        answer(null, msg ?: code ?: ex?.toString() ?: "rejected")
    }

    fun reject(msg: String?, ex: Exception?) = reject(msg, null, ex, null)

    fun reject(msg: String?, code: String?) = reject(msg, code, null, null)

    fun reject(msg: String?) = reject(msg, null, null, null)
}
