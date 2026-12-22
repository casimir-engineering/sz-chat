// The home's question to the person when an app from another developer wants to use the phone's Friends account
// (ADR 0031). The app starts it for a result (FriendsHome.ACTION_ALLOW); who is asking is the platform's calling
// package, never anything the intent says. The answer is kept per package and signing certificate (Access): an
// allowed app is not asked again, a refused one only when it asks again on the person's request (EXTRA_ASK_AGAIN).
// The result is RESULT_OK when the app may use Friends.

package app.shenzhen.friends.home

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.AlertDialog
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle

class AccessActivity : Activity() {
    private var answered = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        FriendsHome.appContext = applicationContext
        if (!protectConsentWindow()) return finish(false)
        val app = callingPackage
        if (app == null || app == packageName) return finish(false)
        if (FriendsHome.thirdParty(this) || FriendsHome.role(this) != FriendsHome.Role.Home) return finish(false)
        when (Access.decision(this, app)) {
            Access.Decision.ALLOWED -> return finish(true)
            Access.Decision.REFUSED -> if (!intent.getBooleanExtra(EXTRA_ASK_AGAIN, false)) return finish(false)
            Access.Decision.UNKNOWN -> {}
        }
        ask(app)
    }

    // Guest builds include this class for EXTRA_ASK_AGAIN but register neither this
    // activity nor the home-only permission. Refuse to prompt without protection.
    @SuppressLint("MissingPermission") // Guest manifest, guarded at runtime below.
    private fun protectConsentWindow(): Boolean {
        if (Build.VERSION.SDK_INT < 31) return true
        if (checkSelfPermission(Manifest.permission.HIDE_OVERLAY_WINDOWS) != PackageManager.PERMISSION_GRANTED) return false
        window.setHideOverlayWindows(true)
        return true
    }

    private fun ask(app: String) {
        val name = FriendsHome.label(this, app)
        val home = FriendsHome.label(this, packageName)
        val signer = FriendsHome.signer(this, app)?.split(",")?.firstOrNull().orEmpty()
        // The first 16 bytes, in groups of four hex digits: enough to compare with what the developer publishes.
        val short = signer.take(32).chunked(4).joinToString(" ")
        val icon = try { packageManager.getApplicationIcon(app) } catch (e: Exception) { null }
        val night = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        val theme = if (night) android.R.style.Theme_DeviceDefault_Dialog_Alert
        else android.R.style.Theme_DeviceDefault_Light_Dialog_Alert
        val dialog = AlertDialog.Builder(this, theme)
            .setIcon(icon)
            .setTitle("Let $name use your Friends account?")
            .setMessage(
                "$name will see your friends and your conversations, and can send messages and files to your " +
                    "friends as you.\n\n" +
                    "Your account stays in $home. You can take this back at any time in $home, under Settings, " +
                    "Friends.\n\n" +
                    "App: $app\nDeveloper certificate: $short",
            )
            .setPositiveButton("Allow") { _, _ -> decide(app, Access.Decision.ALLOWED) }
            .setNegativeButton("Don't allow") { _, _ -> decide(app, Access.Decision.REFUSED) }
            .setOnCancelListener { finish(false) }
            .create()
        dialog.setCanceledOnTouchOutside(false)
        dialog.setOnShowListener {
            // Taps meant for the app underneath must not land on Allow: it works only after a moment, and never
            // through another window drawn over it.
            val allow = dialog.getButton(AlertDialog.BUTTON_POSITIVE)
            allow.filterTouchesWhenObscured = true
            allow.isEnabled = false
            allow.postDelayed({ allow.isEnabled = true }, 700)
        }
        dialog.show()
    }

    private fun decide(app: String, decision: Access.Decision) {
        Access.set(this, app, decision)
        finish(decision == Access.Decision.ALLOWED)
    }

    private fun finish(allowed: Boolean) {
        if (answered) return
        answered = true
        setResult(if (allowed) RESULT_OK else RESULT_CANCELED)
        finish()
    }

    companion object {
        /** Ask again an app the person refused: only on the person's own request in that app. */
        const val EXTRA_ASK_AGAIN = "app.shenzhen.friends.extra.ASK_AGAIN"
    }
}
