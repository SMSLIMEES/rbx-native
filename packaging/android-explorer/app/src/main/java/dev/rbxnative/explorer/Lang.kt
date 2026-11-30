package dev.rbxnative.explorer

import android.content.Context
import java.util.Locale

/**
 * The interface language the page picked in its settings (`ru`/`en`), for
 * the app's own messages and windows. Before the page has said anything,
 * the system language decides.
 */
object L {
    @Volatile
    var en: Boolean = !Locale.getDefault().language.let { it == "ru" || it == "uk" || it == "be" || it == "kk" }

    fun t(ru: String, en: String): String = if (this.en) en else ru

    fun load(context: Context) {
        val code = context.getSharedPreferences("ui", Context.MODE_PRIVATE).getString("lang", null) ?: return
        en = code == "en"
    }

    fun save(context: Context, code: String) {
        en = code == "en"
        context.getSharedPreferences("ui", Context.MODE_PRIVATE).edit().putString("lang", code).apply()
    }
}
