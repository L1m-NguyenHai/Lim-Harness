package dev.lim.harness.mobile

import android.content.Context
import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView

/** The one server this app talks to. */
object Server {
    private const val FILE = "server"
    private const val ORIGIN = "origin"

    fun saved(context: Context): String? =
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).getString(ORIGIN, null)

    /** Keeps the address. Moving to another server first removes what the old one stored here. */
    fun save(context: Context, origin: String) {
        val old = saved(context)
        if (old == origin) return
        if (old != null) forget(context)
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).edit().putString(ORIGIN, origin).apply()
    }

    private fun forget(context: Context) {
        CookieManager.getInstance().removeAllCookies(null)
        CookieManager.getInstance().flush()
        WebStorage.getInstance().deleteAllData()
        // The cache is shared by every WebView of the app, but only a WebView can clear it.
        val web = WebView(context)
        web.clearCache(true)
        web.destroy()
    }
}
