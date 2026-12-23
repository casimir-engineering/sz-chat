package org.telegram.friends

import android.content.Intent
import android.content.pm.ServiceInfo
import org.junit.Assert.*
import org.junit.Test

class BackgroundCallsTest {
    @Test fun enabledMessageListenerRestoresWithBackgroundCallingDisabled() {
        for (action in listOf(Intent.ACTION_MY_PACKAGE_REPLACED, Intent.ACTION_BOOT_COMPLETED)) {
            assertTrue(shouldRestoreListener(action, false, false, false, messages = true))
            assertFalse(shouldRestoreListener(action, false, true, true, messages = false))
        }
        assertFalse(shouldRestoreListener(null, false, false, false, messages = true))
        assertFalse(shouldRestoreListener(Intent.ACTION_LOCKED_BOOT_COMPLETED, false, false, false, messages = true))
    }

    @Test fun upgradeAndBootOnlyResumeAnExistingAllowedListener() {
        for (action in listOf(Intent.ACTION_MY_PACKAGE_REPLACED, Intent.ACTION_BOOT_COMPLETED)) {
            assertTrue(shouldRestoreListener(action, enabled = true, previous = true, allowed = true))
            assertFalse(shouldRestoreListener(action, enabled = false, previous = true, allowed = true))
            assertFalse(shouldRestoreListener(action, enabled = true, previous = false, allowed = true))
            assertFalse(shouldRestoreListener(action, enabled = true, previous = true, allowed = false))
        }
        for (action in listOf(null, Intent.ACTION_LOCKED_BOOT_COMPLETED, Intent.ACTION_PACKAGE_REPLACED, "other"))
            assertFalse(shouldRestoreListener(action, enabled = true, previous = true, allowed = true))
    }

    @Test fun declineAndEndCannotCrossAnAnswerOrTargetANewCall() {
        val decline = IncomingNotifications.DECLINE
        val end = IncomingNotifications.END
        for (phase in listOf(null, Phase.Incoming, Phase.Outgoing, Phase.Active)) {
            for (action in listOf(decline, end)) {
                assertFalse(canEndFromNotification(action, false, phase, false))
                assertFalse(canEndFromNotification(action, true, phase, true))
            }
            assertEquals(phase == Phase.Incoming, canEndFromNotification(decline, true, phase, false))
            assertEquals(phase == Phase.Active || phase == Phase.Outgoing,
                canEndFromNotification(end, true, phase, false))
            assertFalse(canEndFromNotification(IncomingNotifications.ANSWER, true, phase, false))
        }
    }

    @Test fun idleListenerNeverRequestsMicrophoneAndHangupDropsItAgain() {
        val special = ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
        val mic = ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        for (sdk in 29..36) {
            val idle = if (sdk >= 34) special else 0
            val capture = if (sdk >= 30) mic else 0
            assertEquals(idle, callServiceTypes(sdk, true, false))
            assertEquals(capture, callServiceTypes(sdk, false, true))
            assertEquals(idle or capture, callServiceTypes(sdk, true, true))
            assertEquals(0, callServiceTypes(sdk, true, false) and mic)
        }
    }
}
