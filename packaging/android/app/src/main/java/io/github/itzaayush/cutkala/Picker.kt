package io.github.itzaayush.cutkala

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.system.Os
import android.webkit.MimeTypeMap
import android.widget.ProgressBar
import android.widget.Toast
import androidx.activity.result.ActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import java.io.File
import java.io.FileInputStream
import java.io.IOException
import kotlin.concurrent.thread

private const val STORAGE = "com.android.externalstorage.documents"
private const val DOWNLOADS = "com.android.providers.downloads.documents"

/**
 * Android's own file picker. It answers with links; the editor works with files, so a link is turned
 * into the file behind it, which stays where it is. What has no file on this device (a cloud drive) is
 * copied to it.
 */
class Picker(private val activity: MainActivity) {
    private class Ask(val kind: Int, val folder: String, val name: String, val endings: List<String>)

    private var ask: Ask? = null
    private var inSettings = false
    /** "Not now" was the answer to the question for file access. It is asked once each time the app runs. */
    private var refused = false
    private val launcher = activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult(), ::picked)

    /** `endings` is separated by commas; empty for every file. */
    fun pick(kind: Int, folder: String, name: String, endings: String) {
        ask = Ask(kind, folder, name, endings.split(',').filter { it.isNotEmpty() })
        if (Environment.isExternalStorageManager() || refused) open() else askForAccess()
    }

    private fun askForAccess() {
        AlertDialog.Builder(activity)
            .setTitle("Let Cutkala reach your clips")
            .setMessage("Cutkala edits your videos where they are, without copying them. For that, Android asks you to allow access to files. Nothing leaves this device: Cutkala has no network permission.\n\nWithout it you can still choose clips, but each one is copied first.")
            .setPositiveButton("Continue") { _, _ ->
                inSettings = true
                val page = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${activity.packageName}"))
                runCatching { activity.startActivity(page) }
                    .recoverCatching { activity.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)) }
                    .onFailure { backFromSettings() }
            }
            .setNegativeButton("Not now") { _, _ -> refuse() }
            .setOnCancelListener { refuse() }
            .show()
    }

    private fun refuse() {
        refused = true
        open()
    }

    /** The picker opens by itself once the user is back. */
    fun backFromSettings() {
        if (!inSettings) return
        inSettings = false
        refused = !Environment.isExternalStorageManager()
        open()
    }

    private fun open() {
        val a = ask ?: return
        val intent = when (a.kind) {
            FOLDER -> Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
            SAVE -> Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                .setType(typeOf(a.name.substringAfterLast('.', "")) ?: "application/octet-stream").putExtra(Intent.EXTRA_TITLE, a.name)
            else -> Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, a.kind == FILES).also { i ->
                    types(a.endings)?.let { i.putExtra(Intent.EXTRA_MIME_TYPES, it) }
                }
        }
        documentOf(a.folder)?.let { intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI, it) }
        runCatching { launcher.launch(intent) }.onFailure {
            say("This device has no file picker")
            answer(emptyList())
        }
    }

    private fun typeOf(ending: String) = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending.lowercase())

    /**
     * What the picker offers: all videos, pictures and sound for clips, and what Android has no type for,
     * as a file of a 360 camera. Null, for every file, where no clips are asked for: a LUT or a project
     * is of no type Android knows, and must never be greyed out.
     */
    private fun types(endings: List<String>): Array<String>? {
        val known = endings.mapNotNull(::typeOf)
        val media = known.map { it.substringBefore('/') }.filter { it in setOf("video", "image", "audio") }.distinct()
        if (media.isEmpty()) return null
        return (media.map { "$it/*" } + known + "application/octet-stream").distinct().toTypedArray()
    }

    private fun picked(result: ActivityResult) {
        val a = ask ?: return
        val data = result.data
        if (result.resultCode != Activity.RESULT_OK || data == null) return answer(emptyList())
        val clip = data.clipData
        val links = if (clip != null) List(clip.itemCount) { clip.getItemAt(it).uri } else listOfNotNull(data.data)
        thread(name = "cutkala-picked") {
            answer(
                when (a.kind) {
                    FOLDER -> listOfNotNull(links.firstOrNull()?.let(::folderOf))
                    SAVE -> listOfNotNull(links.firstOrNull()?.let { target(it, a) })
                    else -> files(links)
                },
            )
        }
    }

    private fun answer(paths: List<String>) {
        ask = null
        activity.picked(paths)
    }

    private fun say(text: String) = activity.runOnUiThread { Toast.makeText(activity, text, Toast.LENGTH_LONG).show() }

    // ---- links to files ---------------------------------------------------------------------------

    /** The document that stands for a folder, for the picker to start in. */
    private fun documentOf(folder: String): Uri? {
        if (folder.isEmpty() || !File(folder).isDirectory) return null
        val main = Environment.getExternalStorageDirectory().path
        val id = when {
            folder == main || folder.startsWith("$main/") -> "primary:" + folder.removePrefix(main).trimStart('/')
            folder.startsWith("/storage/") -> folder.removePrefix("/storage/").let { it.substringBefore('/') + ":" + it.substringAfter('/', "") }
            else -> return null
        }
        return DocumentsContract.buildDocumentUri(STORAGE, id)
    }

    /** `primary:DCIM/a.mp4`, or a drive's number in place of `primary`. */
    private fun onVolume(id: String): String? {
        val inside = id.substringAfter(':', "")
        val root = when (val volume = id.substringBefore(':')) {
            "primary" -> Environment.getExternalStorageDirectory()
            "home" -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
            else -> activity.getSystemService(StorageManager::class.java).storageVolumes.firstOrNull { it.uuid.equals(volume, true) }?.directory ?: File("/storage/$volume")
        }
        return if (inside.isEmpty()) root.path else File(root, inside).path
    }

    private fun column(link: Uri, name: String): String? = runCatching {
        activity.contentResolver.query(link, arrayOf(name), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
    }.getOrNull()

    /** Where the opened file is, for a gallery or file manager that does not say it. */
    private fun opened(link: Uri): String? = runCatching {
        activity.contentResolver.openFileDescriptor(link, "r")?.use { Os.readlink("/proc/self/fd/${it.fd}") }
            ?.replace(Regex("^/mnt/[^/]+/\\d+/emulated/"), "/storage/emulated/")
            ?.replace(Regex("^/data/media/"), "/storage/emulated/")
            ?.replace(Regex("^/mnt/media_rw/"), "/storage/")
    }.getOrNull()

    private fun readable(path: String) = File(path).isFile && runCatching { FileInputStream(path).use { it.read() } }.isSuccess

    /** The file behind a link, if this app can read it. */
    fun fileOf(link: Uri): String? {
        if (link.scheme == "file") return link.path?.takeIf(::readable)
        val ways = sequenceOf<() -> String?>(
            { if (link.authority == STORAGE) runCatching { onVolume(DocumentsContract.getDocumentId(link)) }.getOrNull() else null },
            { if (link.authority == DOWNLOADS) runCatching { DocumentsContract.getDocumentId(link) }.getOrNull()?.takeIf { it.startsWith("raw:") }?.removePrefix("raw:") else null },
            { runCatching { MediaStore.getMediaUri(activity, link) }.getOrNull()?.let { column(it, MediaStore.MediaColumns.DATA) } },
            { column(link, MediaStore.MediaColumns.DATA) },
            { opened(link) },
        )
        return ways.mapNotNull { it() }.firstOrNull(::readable)
    }

    /**
     * Whether this app can still read `path` the next time it opens. Without access to all files,
     * Android lets it read a chosen file where it is only for now: a project would open with its
     * clips missing. Its own copies stay readable.
     */
    private fun lasting(path: String): Boolean {
        if (Environment.isExternalStorageManager()) return true
        val own = listOfNotNull(
            File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS), "Cutkala").path,
            activity.getExternalFilesDir(null)?.path,
            activity.filesDir.path,
        )
        return own.any { path.startsWith("$it/") }
    }

    private fun folderOf(link: Uri): String? {
        val path = if (link.authority == STORAGE) runCatching { onVolume(DocumentsContract.getTreeDocumentId(link)) }.getOrNull() else null
        if (path != null && File(path).canWrite()) return path
        say("Cutkala can't use this folder. Choose one on this device, and allow access to files.")
        return null
    }

    // ---- saving -----------------------------------------------------------------------------------

    /**
     * The file to write. The picker has made an empty one, which goes away again: the app writes its
     * own, and a name that is there already would look like something to replace.
     */
    private fun target(link: Uri, a: Ask): String? {
        val made = if (link.authority == STORAGE) runCatching { onVolume(DocumentsContract.getDocumentId(link)) }.getOrNull() else fileOf(link)
        if (made != null && Environment.isExternalStorageManager()) {
            File(made).takeIf { it.isFile && it.length() == 0L }?.delete()
            val fits = a.endings.isEmpty() || a.endings.any { made.endsWith(".$it", true) }
            return if (fits) made else free(File("$made.${a.endings.first()}")).path
        }
        runCatching { DocumentsContract.deleteDocument(activity.contentResolver, link) }
        val folder = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS), "Cutkala").apply { mkdirs() }
        val name = column(link, OpenableColumns.DISPLAY_NAME) ?: a.name
        say("Cutkala can't write there. It saves in Documents/Cutkala.")
        return free(File(folder, name)).path
    }

    /** `file`, or with a number when the name is taken. */
    private fun free(file: File): File =
        if (!file.exists()) file else generateSequence(1) { it + 1 }.map { File(file.parentFile, "${file.nameWithoutExtension} ($it).${file.extension}") }.first { !it.exists() }

    // ---- copying what is not on the device ----------------------------------------------------------

    private class Stopped : IOException()

    @Volatile private var stop = false

    private fun files(links: List<Uri>): List<String> {
        val found = links.map { it to fileOf(it)?.takeIf(::lasting) }
        val far = found.count { it.second == null }
        if (far == 0) return found.mapNotNull { it.second }
        stop = false
        lateinit var bar: ProgressBar
        lateinit var box: AlertDialog
        activity.runOnUiThread {
            bar = ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal).apply { max = 1000; setPadding(64, 32, 64, 0) }
            box = AlertDialog.Builder(activity).setTitle(if (far == 1) "Copying a file to this device" else "Copying $far files to this device")
                .setView(bar).setNegativeButton("Cancel") { _, _ -> stop = true }.setCancelable(false).show()
        }
        var done = 0
        try {
            return found.map { (link, file) ->
                file ?: copy(link) { part -> activity.runOnUiThread { bar.progress = ((done + part) * 1000 / far).toInt() } }.also { done++ }
            }
        } catch (stopped: Stopped) {
            return emptyList()
        } catch (e: Exception) {
            say("The file could not be copied: ${e.message}")
            return emptyList()
        } finally {
            activity.runOnUiThread { runCatching { box.dismiss() } }
        }
    }

    private fun copy(link: Uri, tell: (Float) -> Unit): String {
        val name = (column(link, OpenableColumns.DISPLAY_NAME) ?: "Clip").replace('/', '_')
        val size = column(link, OpenableColumns.SIZE)?.toLongOrNull() ?: 0L
        val folder = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS), "Cutkala/Clips")
            .takeIf { it.isDirectory || it.mkdirs() } ?: File(activity.getExternalFilesDir(null), "Clips").apply { mkdirs() }
        // chosen before: a clip of the same name and length is the same clip
        File(folder, name).takeIf { size > 1_000_000 && it.length() == size && readable(it.path) }?.let { return it.path }
        if (size > 0 && folder.usableSpace < size + 200_000_000) throw IOException("there is not enough free space")
        val to = free(File(folder, name))
        try {
            val from = activity.contentResolver.openInputStream(link) ?: throw IOException("$name can't be opened")
            from.use { input ->
                to.outputStream().use { output ->
                    val buffer = ByteArray(1 shl 20)
                    var written = 0L
                    var told = 0L
                    while (true) {
                        if (stop) throw Stopped()
                        val n = input.read(buffer)
                        if (n < 0) break
                        output.write(buffer, 0, n)
                        written += n
                        if (size > 0 && written - told > size / 200) {
                            told = written
                            tell((written.toFloat() / size).coerceAtMost(1f))
                        }
                    }
                }
            }
        } catch (e: Exception) {
            to.delete()
            throw e
        }
        return to.path
    }

    companion object {
        // the same numbers as in dialogs.rs; 0 is one file
        private const val FILES = 1
        private const val FOLDER = 2
        private const val SAVE = 3
    }
}
