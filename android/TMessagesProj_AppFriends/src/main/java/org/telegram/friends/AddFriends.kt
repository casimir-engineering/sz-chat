package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
internal fun AddFriends(account: String, inbox: JSONObject?, back: () -> Unit, scanned: String? = null,
                        taken: () -> Unit = {}, open: (String) -> Unit) {
    val ready = inbox != null
    var id by remember { mutableStateOf(scanned.orEmpty()) }
    var sending by remember { mutableStateOf(false) }
    var sent by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    // The request that was just sent: its conversation, and whether the list has shown it waiting.
    var requested by remember { mutableStateOf<String?>(null) }
    var listed by remember { mutableStateOf(false) }
    var answer by remember { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    fun edit(value: String) {
        if (value.length > 128) return
        id = value
        sent = false
        failure = null
        requested = null
    }
    // Once they have answered, the page is ready for the next person. The answer can also go to an earlier chat with
    // them, so the end of this request says it, not a new friend.
    LaunchedEffect(inbox, requested) {
        val waiting = requested ?: return@LaunchedEffect
        val row = inbox?.entries("rows")?.firstOrNull { it.string("conversation_id") == waiting }
        if (inbox == null) return@LaunchedEffect
        if (row?.string("request_direction") == "outgoing") { listed = true; return@LaunchedEffect }
        // The list can be a moment behind the request.
        if (row == null && !listed) kotlinx.coroutines.delay(3_000)
        edit("")
    }
    // Only the Send button may dispatch the reviewed ID. A scan fills the
    // same editable field as keyboard entry and never sends a request.
    LaunchedEffect(scanned, sending) {
        if (scanned != null && !sending) {
            edit(scanned)
            taken()
        }
    }
    val scan = LocalScan.current
    Column(Modifier.fillMaxSize()) {
        Header("Add friends", back = back)
        Nearby(inbox, top = { Column(Modifier.fillMaxWidth().padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            OutlinedTextField(id, ::edit, Modifier.fillMaxWidth(), enabled = !sending,
                textStyle = LocalTextStyle.current.leftToRight(), label = { Text("Their ID") }, singleLine = true, isError = failure != null,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Ascii, autoCorrectEnabled = false))
            OutlinedButton(onClick = { focus.clearFocus(); scan?.invoke() }, enabled = !sending && scan != null,
                modifier = Modifier.fillMaxWidth()) { Text("Scan ID or QR code") }
            val target = id.trim().removePrefix("@")
            Button(onClick = {
                if (sending || sent || target.isBlank()) return@Button
                focus.clearFocus()
                failure = null
                sending = true
                scope.launch {
                    try {
                        val current = FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id")
                        check(account.isNotBlank() && current == account)
                        val result = FriendsHost.call("add_by_id", JSONObject().put("friends_id", target))
                        listed = false
                        answer = result.string("message")
                        requested = result.string("conversation_id").ifBlank { null }
                        sent = true
                    } catch (_: TimeoutCancellationException) {
                        failure = "No response. If the request was sent, it is under Friend requests."
                    } catch (cancel: CancellationException) {
                        throw cancel
                    } catch (error: Exception) {
                        failure = when ((error as? FriendsException)?.code) {
                            "id_is_yours" -> "That’s your ID."
                            "already_friends" -> "You’re already friends."
                            "blocked" -> "This person is blocked."
                            "invalid", "invalid_id", "invalid_friends_id" -> "Check the Friends ID."
                            else -> "Couldn’t send the request. Check the ID and try again."
                        }
                    } finally { sending = false }
                }
            }, enabled = ready && account.isNotBlank() && target.isNotBlank() && !sent && !sending,
                modifier = Modifier.fillMaxWidth()) {
                Text(when { sent -> "Request sent"; sending -> "Sending…"; else -> "Send request" })
            }
            if (sent && answer.isNotBlank()) Text(answer, Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                color = MaterialTheme.colorScheme.onSurfaceVariant)
            failure?.let {
                Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    color = MaterialTheme.colorScheme.error)
            }
        } }, open = open)
    }
}
