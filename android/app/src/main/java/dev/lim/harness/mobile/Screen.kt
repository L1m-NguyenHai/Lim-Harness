package dev.lim.harness.mobile

import android.app.Activity
import android.content.res.Configuration
import android.view.View
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import androidx.annotation.RequiresApi
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsCompat.Type

/**
 * Draws behind the system bars (Android 15 and later insist on it) and pads [root] so nothing sits
 * under the bars, a camera cut-out or the keyboard.
 */
fun Activity.fitScreen(root: View, onKeyboard: (Boolean) -> Unit = {}) {
    WindowCompat.setDecorFitsSystemWindows(window, false)
    val night = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    WindowCompat.getInsetsController(window, root).apply {
        isAppearanceLightStatusBars = !night
        isAppearanceLightNavigationBars = !night
    }
    val handled = Type.systemBars() or Type.displayCutout() or Type.ime()
    ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
        val edges = insets.getInsets(handled)
        view.setPadding(edges.left, edges.top, edges.right, edges.bottom)
        onKeyboard(insets.isVisible(Type.ime()))
        // Zeroed, not consumed: WebView handles insets too and would otherwise keep old ones.
        WindowInsetsCompat.Builder(insets).setInsets(handled, Insets.NONE).build()
    }
}

/**
 * Android 13 and later: takes the back gesture only while there is a page to go back to, so the
 * system can still show its own animation for leaving the app.
 */
@RequiresApi(33)
class BackGesture(private val activity: Activity, action: () -> Unit) {
    private val callback = OnBackInvokedCallback { action() }

    fun take(on: Boolean) {
        val dispatcher = activity.onBackInvokedDispatcher
        if (on) {
            dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback)
        } else {
            dispatcher.unregisterOnBackInvokedCallback(callback)
        }
    }
}
