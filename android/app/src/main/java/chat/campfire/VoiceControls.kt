package chat.campfire

import android.Manifest
import android.content.pm.PackageManager
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
internal fun RoomVoiceButton(client: Api, room: Room) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var status by remember(client, room.id) { mutableStateOf<VoiceStatus?>(null) }
    var open by remember(client, room.id) { mutableStateOf(false) }
    var denied by remember(client, room.id) { mutableStateOf(false) }
    var changing by remember(client, room.id) { mutableStateOf(false) }
    var updateFailed by remember(client, room.id) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val call by VoiceCallService.call.collectAsState()
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted && open && client.isActive && status?.enabled == true) {
            open = false
            VoiceCallService.join(context, room)
        } else if (!granted) {
            denied = true
        }
    }

    LaunchedEffect(client, room.id, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (client.isActive) {
                try {
                    status = client.voiceStatus(room.id)
                } catch (failure: Exception) {
                    if (failure is CancellationException) throw failure
                    status = null
                }
                delay(8_000)
            }
        }
    }

    val current = status
    if (current?.available == true && (current.enabled || current.canManage)) {
        IconButton(onClick = { denied = false; updateFailed = false; open = true }) {
            Icon(painterResource(R.drawable.ic_voice), contentDescription = stringResource(R.string.voice_title))
        }
    }
    if (!open) return
    AlertDialog(
        onDismissRequest = { open = false },
        title = { Text(stringResource(R.string.voice_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(room.name, style = MaterialTheme.typography.titleMedium)
                val names = current?.participants.orEmpty().joinToString(", ") { it.name }
                Text(if (current?.enabled == true) names.ifBlank { stringResource(R.string.voice_empty) }
                    else stringResource(R.string.voice_unavailable))
                if (denied) Text(stringResource(R.string.voice_permission), color = MaterialTheme.colorScheme.error)
                if (call != null) Text(stringResource(R.string.voice_already_joined))
                if (updateFailed) Text(stringResource(R.string.error_request), color = MaterialTheme.colorScheme.error)
                if (current?.available == true && current.canManage) {
                    TextButton(enabled = !changing, onClick = {
                        changing = true
                        updateFailed = false
                        scope.launch {
                            try {
                                client.setRoomVoice(room.id, !current.enabled)
                                status = client.voiceStatus(room.id)
                            } catch (failure: Exception) {
                                if (failure is CancellationException) throw failure
                                updateFailed = true
                            } finally {
                                changing = false
                            }
                        }
                    }) { Text(stringResource(if (current.enabled) R.string.voice_disable else R.string.voice_enable)) }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = !changing && call == null && current?.available == true && current.enabled, onClick = {
                if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                    open = false
                    VoiceCallService.join(context, room)
                } else {
                    permission.launch(Manifest.permission.RECORD_AUDIO)
                }
            }) { Text(stringResource(R.string.voice_join)) }
        },
        dismissButton = { TextButton(onClick = { open = false }) { Text(stringResource(R.string.dismiss)) } },
    )
}

@Composable
internal fun ActiveVoiceCall() {
    val context = LocalContext.current
    val call by VoiceCallService.call.collectAsState()
    val failure by VoiceCallService.error.collectAsState()
    failure?.let { resource ->
        AlertDialog(
            onDismissRequest = VoiceCallService::dismissError,
            title = { Text(stringResource(R.string.voice_title)) },
            text = { Text(stringResource(resource)) },
            confirmButton = {
                TextButton(onClick = VoiceCallService::dismissError) { Text(stringResource(R.string.dismiss)) }
            },
        )
    }

    val active = call ?: return
    Surface(color = MaterialTheme.colorScheme.secondaryContainer, shape = MaterialTheme.shapes.medium) {
        Row(
            Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                Text(active.room.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val detail = when {
                    !active.connected -> stringResource(R.string.voice_connecting)
                    active.participants.isEmpty() -> stringResource(R.string.voice_title)
                    else -> active.participants.joinToString(", ") { it.name }
                }
                Text(detail, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelSmall)
            }
            val output = active.output
            if (active.connected && output != null && output.devices.isNotEmpty()) VoiceOutputMenu(output)
            IconButton(enabled = active.connected, onClick = VoiceCallService::mute) {
                Icon(
                    painterResource(if (active.muted) R.drawable.ic_mic_off else R.drawable.ic_mic),
                    contentDescription = stringResource(if (active.muted) R.string.voice_unmute else R.string.voice_mute),
                )
            }
            IconButton(onClick = { VoiceCallService.stop(context) }) {
                Icon(painterResource(R.drawable.ic_call_end), contentDescription = stringResource(R.string.voice_leave))
            }
        }
    }
}

@Composable
private fun VoiceOutputMenu(output: VoiceOutputState) {
    val context = LocalContext.current
    var open by remember { mutableStateOf(false) }
    fun select(id: Int?) {
        open = false
        if (!VoiceCallService.selectOutput(id)) {
            Toast.makeText(context, R.string.voice_output_failed, Toast.LENGTH_SHORT).show()
        }
    }

    Box {
        IconButton(onClick = { open = true }) {
            Icon(painterResource(R.drawable.ic_voice_output), contentDescription = stringResource(R.string.voice_output))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.voice_output_system)) },
                leadingIcon = { RadioButton(selected = output.selectedId == null, onClick = null) },
                onClick = { select(null) },
                modifier = Modifier.semantics { role = Role.RadioButton; selected = output.selectedId == null },
            )
            output.devices.forEach { device ->
                val kind = stringResource(when (device.kind) {
                    VoiceOutputKind.Speaker -> R.string.voice_output_speaker
                    VoiceOutputKind.Earpiece -> R.string.voice_output_earpiece
                    VoiceOutputKind.Bluetooth -> R.string.voice_output_bluetooth
                    VoiceOutputKind.Wired -> R.string.voice_output_wired
                })
                val label = if (device.name.isBlank()) kind else stringResource(R.string.voice_output_device, kind, device.name)
                DropdownMenuItem(
                    text = { Text(label, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                    leadingIcon = { RadioButton(selected = device.id == output.selectedId && device.id == output.activeId, onClick = null) },
                    onClick = { select(device.id) },
                    modifier = Modifier.semantics {
                        role = Role.RadioButton
                        selected = device.id == output.selectedId && device.id == output.activeId
                    },
                )
            }
        }
    }
}
