package chat.campfire

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import java.io.File

@Composable
internal fun MoreActionsMenu(enabled: Boolean, onSignOut: (() -> Unit)?) {
    val canCheckUpdates = !BuildConfig.DEBUG
    if (!canCheckUpdates && onSignOut == null) return

    var expanded by remember { mutableStateOf(false) }
    var showUpdateDialog by remember { mutableStateOf(false) }
    Box {
        IconButton(enabled = enabled, onClick = { expanded = true }) {
            Icon(painterResource(R.drawable.ic_more), contentDescription = stringResource(R.string.more_actions))
        }
        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            if (canCheckUpdates) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.update_check)) },
                    leadingIcon = { Icon(painterResource(R.drawable.ic_system_update), contentDescription = null) },
                    onClick = {
                        expanded = false
                        showUpdateDialog = true
                    },
                )
            }
            if (onSignOut != null) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.sign_out)) },
                    leadingIcon = { Icon(painterResource(R.drawable.ic_logout), contentDescription = null) },
                    onClick = {
                        expanded = false
                        onSignOut()
                    },
                )
            }
        }
    }

    if (showUpdateDialog) UpdateDialog(onDismiss = { showUpdateDialog = false })
}

@Composable
private fun UpdateDialog(onDismiss: () -> Unit) {
    val context = LocalContext.current
    val updater = remember(context) { GithubUpdater(context) }
    val scope = rememberCoroutineScope()
    var checking by remember { mutableStateOf(true) }
    var downloading by remember { mutableStateOf(false) }
    var available by remember { mutableStateOf<GithubRelease?>(null) }
    var downloaded by remember { mutableStateOf<File?>(null) }
    var message by remember { mutableIntStateOf(R.string.update_current) }

    LaunchedEffect(updater) {
        try {
            available = updater.check()
            if (available != null) message = R.string.update_description
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            message = R.string.update_failed
        } finally {
            checking = false
        }
    }

    val release = available
    AlertDialog(
        onDismissRequest = { if (!downloading) onDismiss() },
        title = {
            Text(if (release == null) stringResource(R.string.update_check)
                else stringResource(R.string.update_available, release.versionName))
        },
        text = {
            if (checking || downloading) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                    Text(stringResource(if (checking) R.string.update_checking else R.string.update_downloading))
                }
            } else {
                Text(stringResource(message))
            }
        },
        confirmButton = {
            if (release == null) {
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.dismiss)) }
            } else {
                TextButton(enabled = !downloading, onClick = {
                    scope.launch {
                        try {
                            message = R.string.update_description
                            if (!context.packageManager.canRequestPackageInstalls()) {
                                context.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.fromParts("package", context.packageName, null)))
                                message = R.string.update_permission
                                return@launch
                            }
                            downloading = true
                            val file = downloaded ?: updater.download(release).also { downloaded = it }
                            val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
                            context.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
                            onDismiss()
                        } catch (error: CancellationException) {
                            throw error
                        } catch (_: Exception) {
                            message = R.string.update_failed
                        } finally {
                            downloading = false
                        }
                    }
                }) { Text(stringResource(R.string.update_install)) }
            }
        },
        dismissButton = if (release == null) null else {
            {
                TextButton(enabled = !downloading, onClick = onDismiss) {
                    Text(stringResource(R.string.dismiss))
                }
            }
        },
    )
}
