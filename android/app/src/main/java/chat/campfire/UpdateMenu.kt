package chat.campfire

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import java.io.File

@Composable
internal fun UpdateMenu(enabled: Boolean) {
    if (BuildConfig.DEBUG) return
    val context = LocalContext.current
    val updater = remember(context) { GithubUpdater(context) }
    val scope = rememberCoroutineScope()
    var checking by remember { mutableStateOf(false) }
    var release by remember { mutableStateOf<GithubRelease?>(null) }
    var downloaded by remember { mutableStateOf<File?>(null) }
    var message by remember { mutableIntStateOf(0) }

    suspend fun check() {
        if (checking) return
        checking = true
        message = 0
        try {
            release = updater.check()
            downloaded = null
            if (release == null) message = R.string.update_current
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            message = R.string.update_failed
        } finally {
            checking = false
        }
    }

    TextButton(enabled = enabled && !checking, onClick = { scope.launch { check() } }) {
        ActionLabel(R.drawable.ic_refresh, stringResource(R.string.update_check))
    }

    release?.let { available ->
        AlertDialog(
            onDismissRequest = { if (!checking) { release = null; downloaded = null } },
            title = { Text(stringResource(R.string.update_available, available.versionName)) },
            text = { Text(stringResource(if (message == 0) R.string.update_description else message)) },
            confirmButton = {
                TextButton(enabled = !checking, onClick = {
                    scope.launch {
                        try {
                            message = 0
                            if (!context.packageManager.canRequestPackageInstalls()) {
                                context.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.fromParts("package", context.packageName, null)))
                                message = R.string.update_permission
                                return@launch
                            }
                            checking = true
                            val file = downloaded ?: updater.download(available).also { downloaded = it }
                            val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
                            context.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
                            release = null
                        } catch (error: CancellationException) {
                            throw error
                        } catch (_: Exception) {
                            message = R.string.update_failed
                        } finally {
                            checking = false
                        }
                    }
                }) { Text(stringResource(if (checking) R.string.update_downloading else R.string.update_install)) }
            },
            dismissButton = {
                TextButton(enabled = !checking, onClick = { release = null; downloaded = null; message = 0 }) {
                    Text(stringResource(R.string.dismiss))
                }
            }
        )
    }
    if (release == null && message != 0) {
        AlertDialog(onDismissRequest = { message = 0 }, text = { Text(stringResource(message)) }, confirmButton = {
            TextButton(onClick = { message = 0 }) { Text(stringResource(R.string.dismiss)) }
        })
    }
}
