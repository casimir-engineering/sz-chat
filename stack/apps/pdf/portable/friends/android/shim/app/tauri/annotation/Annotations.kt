// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT
//
// The annotations of Tauri's Android API (tauri 2.12.5, mobile/android) that Friends' Kotlin half uses, so it compiles
// unchanged in an app without Tauri (friends/docs/android-embedding.md). Kept at run time: the embedding finds
// commands, activity callbacks and argument classes by them, as Tauri does.

package app.tauri.annotation

@Retention(AnnotationRetention.RUNTIME)
annotation class Command

@Retention(AnnotationRetention.RUNTIME)
@Target(AnnotationTarget.FUNCTION)
annotation class ActivityCallback

@Retention(AnnotationRetention.RUNTIME)
@Target(AnnotationTarget.CLASS)
annotation class InvokeArg

/** Tauri's takes the permissions a plugin asks for by alias; Friends asks for its own (NearbyPlugin), so none here. */
@Retention(AnnotationRetention.RUNTIME)
annotation class TauriPlugin
