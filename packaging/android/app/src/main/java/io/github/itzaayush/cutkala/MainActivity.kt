package io.github.itzaayush.cutkala

import android.Manifest
import android.app.ActivityManager
import android.app.AlertDialog
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.storage.StorageManager
import android.provider.Settings
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.google.androidgamesdk.GameActivity
import java.io.File

/** What only Android's Java side can do. Rust calls the public methods from any thread (java.rs). */
class MainActivity : GameActivity() {
    private lateinit var typing: EditText
    private var before = ""
    private var quiet = false
    @Volatile private var opened: String? = null
    private var exporting = "Export"

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.statusBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
        ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { _, insets ->
            val i = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
            nativeInsets(i.left, i.top, i.right, i.bottom)
            insets
        }
        addTypingField()
        ExportService.channel(this)
        take(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
        nativeOpened()
    }

    override fun onPause() {
        nativeLeft()
        super.onPause()
    }

    private fun take(intent: Intent?) {
        val uri = intent?.takeIf { it.action == Intent.ACTION_VIEW }?.data ?: return
        opened = if (uri.scheme == "file") uri.path else pathOf(uri)
    }

    /** The file behind a file manager's link, when it says where it is. */
    private fun pathOf(uri: Uri): String? {
        val last = Uri.decode(uri.lastPathSegment ?: return null)
        val tail = last.substringAfter("primary:", "")
        val main = Environment.getExternalStorageDirectory()
        return sequenceOf(uri.path, last, if (tail.isEmpty()) null else "$main/$tail", "$main/" + uri.path.orEmpty().substringAfter("/external_files/", ""))
            .filterNotNull().firstOrNull { File(it).isFile }
    }

    fun takeOpened(): String = opened.orEmpty().also { opened = null }

    // ---- files ------------------------------------------------------------------------------------

    fun fileAccess(): Boolean = Environment.isExternalStorageManager()

    fun askFileAccess() = runOnUiThread {
        AlertDialog.Builder(this)
            .setTitle("Let Cutkala reach your clips")
            .setMessage("Cutkala edits your videos where they are, also on a USB drive, and saves projects and Reels in folders you can find. For that Android asks you to allow access to all files. Nothing leaves this device: Cutkala has no network permission.")
            .setPositiveButton("Continue") { _, _ ->
                val page = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName"))
                runCatching { startActivity(page) }.onFailure { startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)) }
            }
            .setNegativeButton("Not now", null)
            .show()
    }

    /** One line for each plugged-in drive: its name, a tab, its folder. */
    fun drives(): String = getSystemService(StorageManager::class.java).storageVolumes
        .filter { !it.isPrimary && it.state == Environment.MEDIA_MOUNTED }
        .mapNotNull { v -> v.directory?.let { "${v.getDescription(this).replace('\t', ' ')}\t$it" } }
        .joinToString("\n")

    fun device(): String {
        val memory = ActivityManager.MemoryInfo().also { getSystemService(ActivityManager::class.java).getMemoryInfo(it) }
        val chip = "${Build.SOC_MANUFACTURER} ${Build.SOC_MODEL}"
        return "${Build.MANUFACTURER} ${Build.MODEL}, Android ${Build.VERSION.RELEASE}, $chip, ${memory.totalMem / 1_000_000} MB"
    }

    // ---- exports ----------------------------------------------------------------------------------

    fun exportStarted(label: String) = runOnUiThread {
        exporting = label
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
        }
        runCatching { startForegroundService(Intent(this, ExportService::class.java).putExtra("label", label)) }
    }

    fun exportProgress(percent: Int) {
        getSystemService(NotificationManager::class.java).notify(ExportService.RUNNING, ExportService.running(this, exporting, percent))
    }

    fun exportDone(path: String) {
        MediaScannerConnection.scanFile(this, arrayOf(path), null, null)
        val share = shareIntent(path)
        runOnUiThread {
            endExport("Ready to post", File(path).name, share?.let { PendingIntent.getActivity(this, 2, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT) })
            if (share != null && hasWindowFocus()) {
                AlertDialog.Builder(this).setTitle("Your video is ready").setMessage("Saved as $path")
                    .setPositiveButton("Share") { _, _ -> startActivity(share) }.setNegativeButton("Close", null).show()
            }
        }
    }

    fun exportFailed(why: String) = runOnUiThread {
        if (why.isEmpty()) endExport(null, "", null) else endExport("The export stopped", why, null)
    }

    private fun endExport(title: String?, text: String, open: PendingIntent?) {
        stopService(Intent(this, ExportService::class.java))
        val manager = getSystemService(NotificationManager::class.java)
        manager.cancel(ExportService.RUNNING)
        if (title != null) manager.notify(ExportService.DONE, ExportService.ended(this, title, text, open))
    }

    private fun shareIntent(path: String): Intent? = runCatching {
        val uri = FileProvider.getUriForFile(this, "$packageName.files", File(path))
        val send = Intent(Intent.ACTION_SEND).setType(contentResolver.getType(uri) ?: "video/mp4").putExtra(Intent.EXTRA_STREAM, uri)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        send.clipData = ClipData.newRawUri(null, uri)
        Intent.createChooser(send, null).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }.getOrNull()

    // ---- typing -----------------------------------------------------------------------------------

    /**
     * An invisible field that the on-screen keyboard types into, so that suggestions, swipe typing and
     * every language work. What changes in it is passed on as erased and added characters.
     */
    private fun addTypingField() {
        typing = EditText(this).apply {
            alpha = 0f
            isFocusableInTouchMode = true
            isClickable = false
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_EXTRACT_UI
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
                override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
                override fun afterTextChanged(s: Editable?) = pass(s?.toString().orEmpty())
            })
            setOnKeyListener { _, code, event ->
                // nothing left of what was typed here: erase what the app had before
                val erase = code == KeyEvent.KEYCODE_DEL && text.isEmpty()
                if (erase && event.action == KeyEvent.ACTION_DOWN) nativeTyped(-1)
                erase
            }
        }
        addContentView(typing, FrameLayout.LayoutParams(1, ViewGroup.LayoutParams.WRAP_CONTENT))
    }

    private fun pass(now: String) {
        if (quiet) return
        val old = before.codePoints().toArray()
        val new = now.codePoints().toArray()
        before = now
        var same = 0
        while (same < old.size && same < new.size && old[same] == new[same]) same++
        repeat(old.size - same) { nativeTyped(-1) }
        for (i in same until new.size) nativeTyped(if (new[i] == '\n'.code) -2 else new[i])
    }

    fun showKeyboard() = runOnUiThread {
        quiet = true
        typing.setText("")
        before = ""
        quiet = false
        typing.requestFocus()
        getSystemService(InputMethodManager::class.java).showSoftInput(typing, 0)
    }

    fun hideKeyboard() = runOnUiThread {
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(typing.windowToken, 0)
        typing.clearFocus()
    }

    fun hasClipboardText(): Boolean = getSystemService(ClipboardManager::class.java).primaryClipDescription?.hasMimeType("text/*") == true

    fun clipboardText(): String =
        getSystemService(ClipboardManager::class.java).primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString().orEmpty()

    fun setClipboardText(text: String) = getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(null, text))

    fun buzz() = runOnUiThread { window.decorView.performHapticFeedback(HapticFeedbackConstants.GESTURE_START) }

    fun fatal(why: String) = runOnUiThread {
        AlertDialog.Builder(this).setTitle("Cutkala could not start").setMessage(why).setCancelable(false).setPositiveButton("Close") { _, _ -> finish() }.show()
    }

    companion object {
        init {
            System.loadLibrary("cutkala")
        }

        /** A character, -1 to erase one, -2 for Enter. */
        @JvmStatic external fun nativeTyped(code: Int)
        @JvmStatic external fun nativeInsets(left: Int, top: Int, right: Int, bottom: Int)
        @JvmStatic external fun nativeLeft()
        @JvmStatic external fun nativeOpened()
        @JvmStatic external fun nativeCancelExport()
    }
}