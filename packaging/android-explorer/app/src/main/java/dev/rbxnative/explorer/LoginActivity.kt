package dev.rbxnative.explorer

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.os.Bundle
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView

/**
 * roblox.com's own sign-in page, in a WebView of the app's own. Once the
 * user is in, the page's session cookie (`.ROBLOSECURITY`, the one Studio
 * uses) goes back to [MainActivity] and the WebView forgets it, so the next
 * "add account" starts signed out again. The password never passes through
 * the app: the user types it into Roblox's page.
 */
class LoginActivity : Activity() {
    private lateinit var web: WebView
    private var done = false

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        L.load(this)
        val dp = { value: Int -> TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, value.toFloat(), resources.displayMetrics).toInt() }

        val title = TextView(this).apply {
            text = L.t("Вход в Roblox", "Roblox sign-in")
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(Color.parseColor("#181d17"))
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        val cancel = Button(this, null, android.R.attr.borderlessButtonStyle).apply {
            text = L.t("Отмена", "Cancel")
            setOnClickListener { finishWith(null) }
        }
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(20), dp(8), dp(8), dp(8))
            setBackgroundColor(Color.parseColor("#f7fbf1"))
            addView(title)
            addView(cancel)
        }
        val progress = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(3))
        }
        web = WebView(this).apply {
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            // The "; wv" marker gets some sign-in pages to push the app instead.
            settings.userAgentString = settings.userAgentString.replace("; wv", "")
            webChromeClient = object : WebChromeClient() {
                override fun onProgressChanged(view: WebView, newProgress: Int) {
                    progress.progress = newProgress
                    progress.visibility = if (newProgress >= 100) View.INVISIBLE else View.VISIBLE
                }
            }
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                    val scheme = request.url.scheme.orEmpty()
                    // roblox:// and intent:// links would leave for the Roblox app.
                    return scheme != "https" && scheme != "http"
                }

                override fun onPageFinished(view: WebView, url: String) = check()
                override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) = check()
            }
        }
        setContentView(
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setBackgroundColor(Color.WHITE)
                addView(bar)
                addView(progress)
                addView(web)
            },
        )

        val cookies = CookieManager.getInstance()
        cookies.setAcceptCookie(true)
        cookies.setAcceptThirdPartyCookies(web, true)
        // Start signed out, whatever a previous sign-in left behind.
        cookies.removeAllCookies { web.loadUrl(LOGIN_URL) }
    }

    /** Hands the session back as soon as Roblox has set it. */
    private fun check() {
        if (done) return
        val cookie = sessionCookie() ?: return
        finishWith(cookie)
    }

    private fun sessionCookie(): String? {
        val header = CookieManager.getInstance().getCookie("https://www.roblox.com") ?: return null
        return header.split(';')
            .map { it.trim() }
            .firstOrNull { it.startsWith("$COOKIE=") }
            ?.substringAfter('=')
            ?.takeIf { it.length > 50 }
    }

    private fun finishWith(cookie: String?) {
        if (done) return
        done = true
        setResult(if (cookie != null) RESULT_OK else RESULT_CANCELED, Intent().putExtra(EXTRA_COOKIE, cookie))
        // The app keeps the session (encrypted); the WebView shouldn't.
        CookieManager.getInstance().removeAllCookies(null)
        CookieManager.getInstance().flush()
        finish()
    }

    @Deprecated("Back walks the sign-in pages, then cancels.")
    override fun onBackPressed() {
        if (web.canGoBack()) web.goBack() else finishWith(null)
    }

    override fun onDestroy() {
        web.destroy()
        super.onDestroy()
    }

    companion object {
        const val EXTRA_COOKIE = "cookie"
        private const val COOKIE = ".ROBLOSECURITY"
        private const val LOGIN_URL = "https://www.roblox.com/login"

        /**
         * The cookie's value out of whatever the user pasted: the bare
         * value, `.ROBLOSECURITY=value`, or a whole Cookie header.
         */
        fun cleanCookie(text: String): String {
            val trimmed = text.trim().trim('"', '\'')
            val part = trimmed.split(';').map { it.trim() }.firstOrNull { it.startsWith("$COOKIE=") }
            return (part?.substringAfter('=') ?: trimmed).trim()
        }
    }
}
