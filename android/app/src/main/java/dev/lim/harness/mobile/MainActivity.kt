package dev.lim.harness.mobile

import android.annotation.SuppressLint
import android.app.Activity
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.net.http.SslError
import android.os.Build
import android.os.Bundle
import android.provider.MediaStore
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.PopupMenu
import android.widget.TextView
import android.widget.Toast
import androidx.core.content.FileProvider
import java.io.File

/** Shows the server's web client. The WebView never leaves the server's origin. */
class MainActivity : Activity() {
    private var origin = ""
    private var web: WebView? = null
    private var back: BackGesture? = null

    /** An error is on screen; the page stays hidden until "Try again". */
    private var failed = false

    /** The page's open file request. WebView accepts no other until this one is answered. */
    private var files: ValueCallback<Array<Uri>>? = null
    private var photo: File? = null
    private var question: AlertDialog? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val saved = Server.saved(this)
        if (saved == null) {
            startActivity(Intent(this, ServerActivity::class.java))
            finish()
            return
        }
        origin = saved
        setContentView(R.layout.activity_main)
        val bar = findViewById<View>(R.id.bar)
        // The bar gives its room to the page while the keyboard is open.
        fitScreen(findViewById(R.id.root)) { keyboard -> bar.visibility = if (keyboard) View.GONE else View.VISIBLE }
        findViewById<TextView>(R.id.host).text = origin.removePrefix("https://")
        findViewById<View>(R.id.menu).setOnClickListener(::showMenu)
        findViewById<View>(R.id.retry).setOnClickListener { reload() }
        findViewById<View>(R.id.change).setOnClickListener { changeServer() }
        if (Build.VERSION.SDK_INT >= 33) back = BackGesture(this) { web?.let(::goBack) }
        if (savedInstanceState == null) cameraFolder().listFiles()?.forEach { it.delete() }

        val page = newWebView()
        web = page
        findViewById<ViewGroup>(R.id.page).addView(page, 0)
        if (savedInstanceState == null || page.restoreState(savedInstanceState) == null) page.loadUrl(origin)
    }

    @SuppressLint("SetJavaScriptEnabled") // The web client is a JavaScript app. It gets no bridge into this one.
    private fun newWebView() = WebView(this).apply {
        layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        setBackgroundColor(getColor(R.color.surface))
        settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            setGeolocationEnabled(false)
        }
        webViewClient = Pages()
        webChromeClient = Requests()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        web?.saveState(outState)
    }

    override fun onStop() {
        super.onStop()
        // Writes a fresh sign-in to disk before the system may end the app.
        CookieManager.getInstance().flush()
    }

    override fun onDestroy() {
        question?.dismiss()
        answerFiles(null)
        web?.let {
            (it.parent as? ViewGroup)?.removeView(it)
            it.destroy()
        }
        web = null
        super.onDestroy()
    }

    /** Android 12 and earlier; later versions use [BackGesture]. */
    @Suppress("OVERRIDE_DEPRECATION", "DEPRECATION")
    @SuppressLint("GestureBackNavigation")
    override fun onBackPressed() {
        val page = web
        if (page != null && page.canGoBack()) goBack(page) else super.onBackPressed()
    }

    private fun goBack(page: WebView) {
        hideError(page)
        page.goBack()
    }

    private fun showMenu(anchor: View) {
        PopupMenu(this, anchor).apply {
            menu.add(R.string.menu_reload).setOnMenuItemClickListener { reload(); true }
            menu.add(R.string.menu_change_server).setOnMenuItemClickListener { changeServer(); true }
        }.show()
    }

    private fun changeServer() = startActivity(Intent(this, ServerActivity::class.java))

    private fun reload() {
        val page = web
        if (page == null) {
            recreate()
            return
        }
        if (!failed) {
            page.reload()
            return
        }
        hideError(page)
        // Not reload(): after a failed first load there may be nothing to load again.
        page.loadUrl(page.url?.takeIf { ServerAddress.sameOrigin(origin, it) } ?: origin)
    }

    private fun showError(message: Int, detail: CharSequence = "") {
        if (failed) return
        failed = true
        web?.visibility = View.INVISIBLE
        findViewById<TextView>(R.id.error_text).setText(message)
        findViewById<TextView>(R.id.error_detail).text = detail
        findViewById<View>(R.id.error).visibility = View.VISIBLE
    }

    private fun hideError(page: WebView) {
        failed = false
        findViewById<View>(R.id.error).visibility = View.GONE
        page.visibility = View.VISIBLE
    }

    private fun openOutside(url: Uri) {
        try {
            startActivity(Intent(Intent.ACTION_VIEW, url).addCategory(Intent.CATEGORY_BROWSABLE))
        } catch (_: ActivityNotFoundException) {
            noApp()
        }
    }

    private fun noApp() = Toast.makeText(this, R.string.no_app, Toast.LENGTH_LONG).show()

    // Photos

    private fun cameraFolder() = File(cacheDir, "camera")

    private fun answerFiles(uris: Array<Uri>?) {
        files?.onReceiveValue(uris)
        files = null
    }

    private fun startForFiles(intent: Intent, request: Int) {
        try {
            startActivityForResult(intent, request)
        } catch (_: ActivityNotFoundException) {
            noApp()
            answerFiles(null)
        }
    }

    private fun takePhoto() {
        val file = File(cameraFolder().apply { mkdirs() }, "photo-${System.currentTimeMillis()}.jpg")
        photo = file
        val uri = FileProvider.getUriForFile(this, "$packageName.files", file)
        val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE)
            .putExtra(MediaStore.EXTRA_OUTPUT, uri)
            .addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION)
        intent.clipData = ClipData.newRawUri("", uri)
        startForFiles(intent, CAMERA)
    }

    private fun chooseFiles(types: List<String>, multiple: Boolean) {
        val intent = Intent(Intent.ACTION_GET_CONTENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType(types.singleOrNull() ?: "*/*")
            .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple)
        if (types.size > 1) intent.putExtra(Intent.EXTRA_MIME_TYPES, types.toTypedArray())
        startForFiles(intent, PICKER)
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode != CAMERA && requestCode != PICKER) return
        val uris: List<Uri> = when {
            resultCode != RESULT_OK -> emptyList()
            requestCode == CAMERA -> listOfNotNull(
                photo?.takeIf { it.length() > 0 }?.let { FileProvider.getUriForFile(this, "$packageName.files", it) },
            )
            else -> picked(data)
        }
        answerFiles(uris.toTypedArray().takeIf { it.isNotEmpty() })
    }

    /** The picker may be any app: only content addresses that are not this app's own are passed on. */
    private fun picked(data: Intent?): List<Uri> {
        val clip = data?.clipData
        val uris = if (clip != null) (0 until clip.itemCount).mapNotNull { clip.getItemAt(it).uri } else listOfNotNull(data?.data)
        return uris.filter { it.scheme == "content" && it.authority?.substringAfterLast('@') != "$packageName.files" }
    }

    private inner class Requests : WebChromeClient() {
        override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
            answerFiles(null)
            files = callback
            val types = params.acceptTypes.flatMap { it.split(',') }.map { it.trim() }.filter { '/' in it }
            val multiple = params.mode == FileChooserParams.MODE_OPEN_MULTIPLE
            val images = types.isEmpty() || types.any { it.startsWith("image/") }
            when {
                images && params.isCaptureEnabled -> takePhoto()
                images -> question = AlertDialog.Builder(this@MainActivity)
                    .setItems(arrayOf(getString(R.string.photo_take), getString(R.string.photo_choose))) { _, item ->
                        if (item == 0) takePhoto() else chooseFiles(types, multiple)
                    }
                    .setOnCancelListener { answerFiles(null) }
                    .show()
                else -> chooseFiles(types, multiple)
            }
            return true
        }
    }

    private inner class Pages : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val url = request.url
            if (ServerAddress.sameOrigin(origin, url.toString())) return false
            // Only what the person tapped opens elsewhere, and only as a web page or a mail.
            if (request.isForMainFrame && request.hasGesture() && url.scheme?.lowercase() in OUTSIDE) {
                openOutside(url)
            }
            return true
        }

        /** The one way past [shouldOverrideUrlLoading] is a form sent to another site. */
        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            if (failed || ServerAddress.sameOrigin(origin, url)) return
            view.stopLoading()
            showError(R.string.error_left)
        }

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
            if (Build.VERSION.SDK_INT >= 33) back?.take(view.canGoBack())
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (!request.isForMainFrame) return
            val message = when (error.errorCode) {
                ERROR_HOST_LOOKUP -> R.string.error_lookup
                ERROR_CONNECT, ERROR_TIMEOUT, ERROR_IO -> R.string.error_connect
                else -> R.string.error_other
            }
            showError(message, error.description)
        }

        /** A bad certificate always ends the connection. There is deliberately no way to go on. */
        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
            handler.cancel()
            if (!ServerAddress.sameOrigin(origin, error.url)) return
            showError(
                when (error.primaryError) {
                    SslError.SSL_IDMISMATCH -> R.string.error_cert_name
                    SslError.SSL_DATE_INVALID, SslError.SSL_EXPIRED, SslError.SSL_NOTYETVALID -> R.string.error_cert_date
                    else -> R.string.error_cert_untrusted
                },
            )
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            (view.parent as? ViewGroup)?.removeView(view)
            view.destroy()
            if (web === view) web = null
            if (Build.VERSION.SDK_INT >= 33) back?.take(false)
            failed = false
            showError(R.string.error_crashed)
            return true
        }
    }

    private companion object {
        const val CAMERA = 1
        const val PICKER = 2
        val OUTSIDE = setOf("https", "http", "mailto")
    }
}
