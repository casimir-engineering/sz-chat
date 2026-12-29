package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

/** Up to which size a friend's photos arrive without asking, on mobile data and on Wi-Fi. The words are the library's. */
@Composable
internal fun AutoFiles(settings: JSONObject?) {
    val sizes = settings?.optJSONObject("auto_files") ?: return
    val run = settingsAction()
    var open by remember { mutableStateOf<String?>(null) }
    Column {
        Text(sizes.string("label").asLabel(), Modifier.findable(sizes.string("label")).padding(start = 18.dp, top = 18.dp, end = 18.dp, bottom = 4.dp),
            color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.SemiBold)
        Text(sizes.string("note").asLabel(), Modifier.padding(horizontal = 18.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
        for (field in listOf("mobile", "wifi")) {
            val row = sizes.optJSONObject(field) ?: continue
            Column(Modifier.findable(row.string("label")).fillMaxWidth().clickable(role = Role.Button) { open = field }.padding(horizontal = 18.dp, vertical = 12.dp)) {
                Text(row.string("label").asLabel(), fontSize = 17.sp)
                Text(row.string("value_label").asLabel(), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
            }
        }
    }
    val field = open ?: return
    val row = sizes.optJSONObject(field) ?: return
    AlertDialog(onDismissRequest = { open = null }, title = { Text(row.string("label")) }, text = {
        Column {
            row.entries("choices").forEach { choice ->
                val mb = choice.optInt("mb")
                Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(mb == row.optInt("mb"), role = Role.RadioButton) {
                    open = null
                    run("set_auto_files", JSONObject().put("${field}_mb", mb))
                }, verticalAlignment = Alignment.CenterVertically) {
                    RadioButton(mb == row.optInt("mb"), onClick = null)
                    Text(choice.string("label").asLabel(), Modifier.padding(start = 14.dp), fontSize = 16.sp)
                }
            }
        }
    }, confirmButton = { TextButton(onClick = { open = null }) { Text("Cancel") } })
}
