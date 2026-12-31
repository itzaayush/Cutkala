package io.github.itzaayush.cutkala

import android.Manifest
import android.animation.ObjectAnimator
import android.animation.PropertyValuesHolder
import android.animation.ValueAnimator
import android.app.ActivityManager
import android.app.AlertDialog
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.animation.AccelerateDecelerateInterpolator
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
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
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
        ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { _, insets ->
            val i = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            nativeInsets(i.left, i.top, i.right, i.bottom)
            nativeKeyboard(insets.getInsets(WindowInsetsCompat.Type.ime()).bottom)
            insets
        }
        addTypingField()
        showLoader()
        noHighlight(window.decorView)
        ExportService.channel(this)
        take(intent)
    }

    // ---- loading ----------------------------------------------------------------------------------

    private var loader: View? = null
    private var loaderSince = 0L

    /** Shown until the editor has drawn itself: the mark, the name, and a line that runs. */
    private fun showLoader() {
        val d = resources.displayMetrics.density
        val wrap = ViewGroup.LayoutParams.WRAP_CONTENT
        val mark = ImageView(this)
        mark.setImageResource(R.mipmap.ic_launcher)
        val name = TextView(this)
        name.text = "Cutkala"
        name.textSize = 28f
        name.setTextColor(0xFFEDEDEE.toInt())
        name.typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        val line = TextView(this)
        line.text = "The art of the cut"
        line.textSize = 14f
        line.setTextColor(0xFF8E8E93.toInt())
        val bar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal)
        bar.isIndeterminate = true
        bar.indeterminateTintList = ColorStateList.valueOf(0xFFFF8A4C.toInt())
        val column = LinearLayout(this)
        column.orientation = LinearLayout.VERTICAL
        column.gravity = Gravity.CENTER_HORIZONTAL
        column.addView(mark, LinearLayout.LayoutParams((96 * d).toInt(), (96 * d).toInt()))
        column.addView(name, LinearLayout.LayoutParams(wrap, wrap).apply { topMargin = (20 * d).toInt() })
        column.addView(line, LinearLayout.LayoutParams(wrap, wrap).apply { topMargin = (4 * d).toInt() })
        column.addView(bar, LinearLayout.LayoutParams((168 * d).toInt(), wrap).apply { topMargin = (28 * d).toInt() })
        val box = FrameLayout(this)
        box.setBackgroundColor(0xFF101114.toInt())
        // keeps the touches from the editor under it
        box.isClickable = true
        box.addView(column, FrameLayout.LayoutParams(wrap, wrap, Gravity.CENTER))
        addContentView(box, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        val breathe = ObjectAnimator.ofPropertyValuesHolder(mark, PropertyValuesHolder.ofFloat(View.SCALE_X, 1f, 1.07f), PropertyValuesHolder.ofFloat(View.SCALE_Y, 1f, 1.07f))
        breathe.duration = 850L
        breathe.repeatCount = ValueAnimator.INFINITE
        breathe.repeatMode = ValueAnimator.REVERSE
        breathe.interpolator = AccelerateDecelerateInterpolator()
        breathe.start()
        loader = box
        loaderSince = SystemClock.uptimeMillis()
        // never in the way for long, whatever happens
        box.postDelayed(Runnable { ready() }, 20000L)
    }

    /** The editor has drawn itself: the loading screen fades away. */
    fun ready() {
        runOnUiThread {
            val box = loader
            if (box != null) {
                loader = null
                val wait = maxOf(0L, 1100L - (SystemClock.uptimeMillis() - loaderSince))
                box.animate().alpha(0f).setStartDelay(wait).setDuration(280L).withEndAction {
                    (box.parent as? ViewGroup)?.removeView(box)
                }.start()
            }
        }
    }

    /** After a key press Android lays a pale film over the view that has the keyboard: here, the whole app. */
    private fun noHighlight(view: View) {
        view.defaultFocusHighlightEnabled = false
        if (view is ViewGroup) for (i in 0 until view.childCount) noHighlight(view.getChildAt(i))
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

    /**
     * The process ends with its window. The Rust side's event loop cannot end by itself, which
     * GameActivity would wait for here forever, and cannot start twice in one process. Unsaved work
     * went to the recovery file in onPause.
     */
    override fun onDestroy() {
        getSystemService(NotificationManager::class.java).cancel(ExportService.RUNNING)
        if (isChangingConfigurations) {
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
        }
        Process.killProcess(Process.myPid())
        super.onDestroy()
    }

    private var lastBack = 0L

    /** Back closes what is open. Twice leaves the app, which goes on in the background. */
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.keyCode != KeyEvent.KEYCODE_BACK) return super.dispatchKeyEvent(event)
        if (event.action == KeyEvent.ACTION_UP && !event.isCanceled) {
            val now = SystemClock.uptimeMillis()
            if (now - lastBack < 1500) moveTaskToBack(true) else nativeTyped(-3)
            lastBack = now
        }
        return true
    }

    private fun take(intent: Intent?) {
        val uri = intent?.takeIf { it.action == Intent.ACTION_VIEW }?.data ?: return
        opened = picker.fileOf(uri)
        if (opened == null) Toast.makeText(this, "Open it from Cutkala: choose Open Project", Toast.LENGTH_LONG).show()
    }

    fun takeOpened(): String = opened.orEmpty().also { opened = null }

    // ---- files ------------------------------------------------------------------------------------

    private val picker = Picker(this)
    @Volatile private var pickedPaths = ""

    /** 0 one file, 1 files, 2 a folder, 3 a file to save to. The answer comes with nativePicked. */
    fun pick(kind: Int, folder: String, name: String, endings: String) = runOnUiThread { picker.pick(kind, folder, name, endings) }

    fun picked(paths: List<String>) {
        pickedPaths = paths.joinToString("\n")
        nativePicked()
    }

    /** One path a line. Empty when nothing was chosen. */
    fun takePicked(): String = pickedPaths.also { pickedPaths = "" }

    override fun onResume() {
        super.onResume()
        picker.backFromSettings()
    }

    /** `buttons` one a line, the main one first. The answer is its number, or -1 for Back. */
    fun message(title: String, text: String, buttons: String) = runOnUiThread {
        val names = buttons.split('\n')
        val box = AlertDialog.Builder(this).setTitle(title).setMessage(text).setPositiveButton(names[0]) { _, _ -> nativeAnswered(0) }
        if (names.size > 1) box.setNegativeButton(names.last()) { _, _ -> nativeAnswered(names.size - 1) }
        if (names.size > 2) box.setNeutralButton(names[1]) { _, _ -> nativeAnswered(1) }
        box.setOnCancelListener { nativeAnswered(-1) }.show()
    }

    fun device(): String {
        val memory = ActivityManager.MemoryInfo().also { getSystemService(ActivityManager::class.java).getMemoryInfo(it) }
        val chip = "${Build.SOC_MANUFACTURER} ${Build.SOC_MODEL}"
        return "${Build.MANUFACTURER} ${Build.MODEL}, Android ${Build.VERSION.RELEASE}, $chip, ${memory.totalMem / 1_000_000} MB"
    }

    /** Android's thermal status, 0 (cool) to 6 (shutting down). */
    fun heat(): Int = getSystemService(PowerManager::class.java).currentThermalStatus

    fun battery(): Int = getSystemService(BatteryManager::class.java).getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)

    /** The rates the screen has at its present resolution, one a line. */
    @Suppress("DEPRECATION") // `display` is missing before the window is up
    fun screenRates(): String {
        val screen = windowManager.defaultDisplay
        val now = screen.mode
        return screen.supportedModes.filter { it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight }
            .joinToString("\n") { it.refreshRate.toString() }
    }

    fun screenRate(rate: Float) = runOnUiThread {
        window.attributes = window.attributes.apply { preferredRefreshRate = rate }
    }

    fun share(path: String) {
        val share = shareIntent(path)
        runOnUiThread {
            if (share == null || runCatching { startActivity(share) }.isFailure) Toast.makeText(this, "This file can't be shared from here: $path", Toast.LENGTH_LONG).show()
        }
    }

    fun openLink(url: String) = runOnUiThread {
        runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
            .onFailure { Toast.makeText(this, "No browser opened $url", Toast.LENGTH_LONG).show() }
    }

    // ---- mouse and touchpad -----------------------------------------------------------------------

    private var held = 0
    private var swipe: Pair<Float, Float>? = null

    private fun isMouse(e: MotionEvent) = e.isFromSource(InputDevice.SOURCE_MOUSE)

    override fun dispatchTouchEvent(e: MotionEvent): Boolean {
        if (!isMouse(e)) return super.dispatchTouchEvent(e)
        mouse(e)
        return true
    }

    override fun dispatchGenericMotionEvent(e: MotionEvent): Boolean {
        if (!isMouse(e)) return super.dispatchGenericMotionEvent(e)
        mouse(e)
        return true
    }

    /** GameActivity would make a finger of it: no right button, no wheel, nothing under the pointer. */
    private fun mouse(e: MotionEvent) {
        val x = e.x
        val y = e.y
        val action = e.actionMasked
        // Two fingers on a touchpad arrive as a finger that moves as they do
        if (Build.VERSION.SDK_INT >= 34 && e.classification == MotionEvent.CLASSIFICATION_TWO_FINGER_SWIPE) {
            val from = swipe ?: (x to y)
            swipe = if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) null else x to y
            if (action == MotionEvent.ACTION_MOVE) nativeMouse(SCROLL, 0f, 0f, x - from.first, y - from.second)
            return
        }
        if (Build.VERSION.SDK_INT >= 34 && e.classification == MotionEvent.CLASSIFICATION_PINCH) {
            if (action == MotionEvent.ACTION_MOVE) nativeMouse(PINCH, 0f, 0f, e.getAxisValue(MotionEvent.AXIS_GESTURE_PINCH_SCALE_FACTOR), 0f)
            return
        }
        when (action) {
            MotionEvent.ACTION_SCROLL -> {
                nativeMouse(MOVE, x, y, 0f, 0f)
                nativeMouse(WHEEL, x, y, -e.getAxisValue(MotionEvent.AXIS_HSCROLL), e.getAxisValue(MotionEvent.AXIS_VSCROLL))
            }
            MotionEvent.ACTION_HOVER_EXIT -> if (e.buttonState == 0) nativeMouse(GONE, x, y, 0f, 0f)
            else -> {
                nativeMouse(MOVE, x, y, 0f, 0f)
                buttons(x, y, when (action) {
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> 0
                    // a tap on a touchpad may name no button
                    MotionEvent.ACTION_DOWN -> if (e.buttonState == 0) MotionEvent.BUTTON_PRIMARY else e.buttonState
                    MotionEvent.ACTION_MOVE -> if (e.buttonState == 0) held else e.buttonState
                    else -> e.buttonState
                })
            }
        }
    }

    private fun buttons(x: Float, y: Float, now: Int) {
        for ((i, b) in intArrayOf(MotionEvent.BUTTON_PRIMARY, MotionEvent.BUTTON_SECONDARY, MotionEvent.BUTTON_TERTIARY).withIndex()) {
            if ((now xor held) and b != 0) nativeMouse(BUTTON, x, y, i.toFloat(), if (now and b != 0) 1f else 0f)
        }
        held = now
    }

    // ---- exports ----------------------------------------------------------------------------------

    fun exportStarted(label: String) = runOnUiThread {
        exporting = label
        ExportService.over = false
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
            if (hasWindowFocus()) {
                AlertDialog.Builder(this).setTitle("Your video is ready").setMessage("Saved as $path")
                    .apply { if (share != null) setPositiveButton("Share") { _, _ -> startActivity(share) } }.setNegativeButton("Close", null).show()
            }
        }
    }

    fun exportFailed(why: String) = runOnUiThread {
        if (why.isEmpty()) endExport(null, "", null) else endExport("The export stopped", why, null)
    }

    private fun endExport(title: String?, text: String, open: PendingIntent?) {
        ExportService.end(this)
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
            // only while something is typed: else a keyboard's shortcuts would end up here
            isFocusable = false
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
                // shortcuts, and keys that move or leave, are for the app
                if (event.isCtrlPressed || code in APP_KEYS) {
                    return@setOnKeyListener if (event.action == KeyEvent.ACTION_DOWN) this@MainActivity.onKeyDown(code, event) else this@MainActivity.onKeyUp(code, event)
                }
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
        typing.isFocusableInTouchMode = true
        typing.requestFocus()
        getSystemService(InputMethodManager::class.java).showSoftInput(typing, 0)
    }

    fun hideKeyboard() = runOnUiThread {
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(typing.windowToken, 0)
        typing.isFocusable = false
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

        /** A character, -1 to erase one, -2 for Enter, -3 for Back. */
        @JvmStatic external fun nativeTyped(code: Int)
        @JvmStatic external fun nativeInsets(left: Int, top: Int, right: Int, bottom: Int)
        @JvmStatic external fun nativeLeft()
        @JvmStatic external fun nativeOpened()
        @JvmStatic external fun nativePicked()
        @JvmStatic external fun nativeAnswered(button: Int)
        @JvmStatic external fun nativeCancelExport()
        @JvmStatic external fun nativeMouse(what: Int, x: Float, y: Float, a: Float, b: Float)

        @JvmStatic external fun nativeKeyboard(height: Int)

        private val APP_KEYS = setOf(
            KeyEvent.KEYCODE_ESCAPE, KeyEvent.KEYCODE_TAB, KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_DPAD_UP,
            KeyEvent.KEYCODE_DPAD_DOWN, KeyEvent.KEYCODE_MOVE_HOME, KeyEvent.KEYCODE_MOVE_END, KeyEvent.KEYCODE_FORWARD_DEL,
        )
        private const val MOVE = 0
        private const val BUTTON = 1
        private const val WHEEL = 2
        private const val SCROLL = 3
        private const val PINCH = 4
        private const val GONE = 5
    }
}