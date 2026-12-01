package dev.rbxnative.explorer

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

/**
 * The Roblox accounts on this phone. Each is an Open Cloud API key
 * ([KIND_KEY]) or a signed-in session's `.ROBLOSECURITY` cookie
 * ([KIND_COOKIE]), plus what the app last learned about it (`summary`)
 * and the games the user added by hand (`extra`). A sign-in may carry an
 * API key as well (`key`), so one account both sees everything and can
 * save without publishing.
 *
 * The whole list is one secret in a [KeyVault], so the cookies and keys
 * are never on disk in the clear. Which account is active is a plain
 * preference. Not thread-safe on its own: [MainActivity] calls it under
 * its own lock.
 */
class Accounts(context: Context) {

    class Account(
        val id: String,
        val kind: String,
        val secret: String,
        var summary: JSONObject = JSONObject(),
        val extra: MutableList<String> = mutableListOf(),
        /**
         * A sign-in's own API key, for what only a key can do: save a
         * place without publishing it. Empty when none was added.
         */
        var key: String = "",
        /** What [key] may do: `name`, `all`, `universes`. */
        var keyInfo: JSONObject = JSONObject(),
    ) {
        val isCookie get() = kind == KIND_COOKIE

        /** Whether [key] may write to universe [id]. */
        fun keyCovers(id: String): Boolean {
            if (key.isEmpty()) return false
            if (keyInfo.optBoolean("all")) return true
            val list = keyInfo.optJSONArray("universes") ?: return false
            return (0 until list.length()).any { list.optString(it) == id }
        }

        /** "Builder (@builderman)" for the account menu. */
        fun label(): String {
            val user = summary.optJSONObject("user") ?: return if (isCookie) L.t("Аккаунт Roblox", "Roblox account") else L.t("API-ключ", "API key")
            val name = user.optString("name")
            val display = user.optString("displayName")
            return when {
                display.isNotEmpty() && display != name -> "$display (@$name)"
                name.isNotEmpty() -> "@$name"
                else -> "ID " + user.optString("id")
            }
        }

        /** The Roblox user id, to spot the same account added twice. */
        fun userId(): String = summary.optJSONObject("user")?.optString("id").orEmpty()

        fun toJson(): JSONObject = JSONObject()
            .put("id", id)
            .put("kind", kind)
            .put("secret", secret)
            .put("summary", summary)
            .put("extra", JSONArray(extra))
            .put("key", key)
            .put("keyInfo", keyInfo)

        companion object {
            fun fromJson(json: JSONObject): Account? {
                val id = json.optString("id").ifEmpty { return null }
                val secret = json.optString("secret").ifEmpty { return null }
                val extra = json.optJSONArray("extra") ?: JSONArray()
                return Account(
                    id = id,
                    kind = json.optString("kind", KIND_KEY),
                    secret = secret,
                    summary = json.optJSONObject("summary") ?: JSONObject(),
                    extra = (0 until extra.length()).map { extra.optString(it) }.filter { it.isNotEmpty() }.toMutableList(),
                    key = json.optString("key"),
                    keyInfo = json.optJSONObject("keyInfo") ?: JSONObject(),
                )
            }
        }
    }

    private val appContext = context.applicationContext
    private val vault = KeyVault(appContext, "roblox-accounts", "roblox-accounts")
    private val prefs = appContext.getSharedPreferences("roblox-accounts-state", Context.MODE_PRIVATE)
    private var cache: MutableList<Account>? = null

    /** Every account, oldest first. */
    fun all(): MutableList<Account> {
        cache?.let { return it }
        val list = mutableListOf<Account>()
        vault.load()?.let { text ->
            val array = runCatching { JSONArray(text) }.getOrDefault(JSONArray())
            for (i in 0 until array.length()) {
                array.optJSONObject(i)?.let(Account::fromJson)?.let(list::add)
            }
        }
        if (list.isEmpty()) migrate()?.let(list::add)
        cache = list
        if (list.isNotEmpty() && active() == null) prefs.edit().putString("active", list[0].id).apply()
        return list
    }

    fun active(): Account? {
        val list = cache ?: all()
        val id = prefs.getString("active", null)
        return list.firstOrNull { it.id == id } ?: list.firstOrNull()
    }

    fun find(id: String?): Account? = all().firstOrNull { it.id == id }

    fun setActive(id: String) {
        if (find(id) != null) prefs.edit().putString("active", id).apply()
    }

    /**
     * Adds a new account (or replaces the stored one for the same Roblox
     * user and kind, so signing in again refreshes the session) and makes
     * it active.
     */
    fun add(kind: String, secret: String, summary: JSONObject): Account {
        val list = all()
        val userId = summary.optJSONObject("user")?.optString("id").orEmpty()
        val old = list.firstOrNull { it.kind == kind && userId.isNotEmpty() && it.userId() == userId }
        // Signing in again keeps the games added by hand and the API key.
        val account = Account(
            old?.id ?: UUID.randomUUID().toString(), kind, secret, summary, old?.extra ?: mutableListOf(),
            old?.key.orEmpty(), old?.keyInfo ?: JSONObject(),
        )
        if (old != null) list[list.indexOf(old)] = account else list += account
        save()
        setActive(account.id)
        return account
    }

    fun remove(id: String) {
        val list = all()
        list.removeAll { it.id == id }
        save()
        if (prefs.getString("active", null) == id) {
            prefs.edit().apply { if (list.isEmpty()) remove("active") else putString("active", list[0].id) }.apply()
        }
    }

    /** Writes the list after an account's summary or extras changed. */
    fun save() {
        val list = cache ?: return
        if (list.isEmpty()) {
            vault.clear()
        } else {
            vault.save(JSONArray(list.map { it.toJson() }).toString())
        }
    }

    /** Version 0.1 kept one API key and its summary elsewhere: move it in. */
    private fun migrate(): Account? {
        val legacy = KeyVault(appContext)
        val key = legacy.load() ?: return null
        val old = appContext.getSharedPreferences("roblox", Context.MODE_PRIVATE)
        val summary = runCatching { JSONObject(old.getString("summary", "{}") ?: "{}") }.getOrDefault(JSONObject())
        val extra = runCatching { JSONArray(old.getString("extra", "[]")) }.getOrDefault(JSONArray())
        val account = Account(
            UUID.randomUUID().toString(), KIND_KEY, key, summary,
            (0 until extra.length()).map { extra.optString(it) }.filter { it.isNotEmpty() }.toMutableList(),
        )
        cache = mutableListOf(account)
        save()
        legacy.clear()
        old.edit().clear().apply()
        return account
    }

    companion object {
        const val KIND_KEY = "key"
        const val KIND_COOKIE = "cookie"
    }
}
