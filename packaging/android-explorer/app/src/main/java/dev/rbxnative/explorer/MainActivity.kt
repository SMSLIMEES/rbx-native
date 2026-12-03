package dev.rbxnative.explorer

import android.annotation.SuppressLint
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.util.Base64
import android.util.Log
import android.view.View
import android.view.WindowInsetsController
import android.webkit.ConsoleMessage
import android.webkit.JavascriptInterface
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Toast
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.FileNotFoundException
import java.io.InputStream
import java.util.concurrent.Executors

/**
 * RobloxExplorer: the wasm build of `crates/rbx_explorer` in a WebView.
 *
 * The page does everything a user sees — the tree, the property sheet, the
 * script editor — and this activity does what a page can't:
 *  - serves the page out of the APK under an https origin (intercepted, so a
 *    secure context with no server and no network), plus the open file at
 *    `/doc/current`;
 *  - opens files with the system picker or from an "open with" intent, and
 *    writes them back (or to a new file) through the Storage Access
 *    Framework;
 *  - keeps the recent-file list, tints the system bars to the page's theme,
 *    and turns the back gesture into the page's own back;
 *  - talks to Roblox for the account screen ([RobloxCloud]): signs in
 *    (an Open Cloud API key, or roblox.com's own sign-in in [LoginActivity]),
 *    lists the user's games — their own, shared, archived and their
 *    groups' — downloads a place and saves or publishes it back. Several
 *    accounts can be kept; their keys and sessions stay here, encrypted
 *    ([Accounts]); the page only sees a summary (`cloudState`).
 *
 * The bridge the page sees as `window.Android` is [Bridge]; the page's side
 * of the contract is `crates/rbx_explorer/web/index.html`.
 */
class MainActivity : Activity() {
    private lateinit var web: WebView
    private val io = Executors.newSingleThreadExecutor()

    /** Roblox requests, apart from file IO so a slow network blocks nothing else. */
    private val net = Executors.newSingleThreadExecutor()

    /** The bytes `/doc/current` serves: the file being opened right now. */
    @Volatile
    private var current: ByteArray? = null

    /** Where the open document lives, if it can be written back there. */
    private var currentUri: Uri? = null

    /** A file that arrived before the page finished loading. */
    private var pendingUri: Uri? = null
    private var pageReady = false

    /** The save being streamed in from the page, chunk by chunk. */
    private var saveBuffer = ByteArrayOutputStream()
    private var saveBytes: ByteArray? = null

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        L.load(this)
        // chrome://inspect for debug builds only.
        WebView.setWebContentsDebuggingEnabled(
            applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0,
        )
        web = WebView(this)
        web.setBackgroundColor(Color.TRANSPARENT)
        web.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            mediaPlaybackRequiresUserGesture = true
            cacheMode = WebSettings.LOAD_NO_CACHE
            // The page sizes its own text (and has its own code zoom); the
            // system font scale would break the fixed 48 dp rows.
            textZoom = 100
            setSupportZoom(false)
        }
        web.addJavascriptInterface(Bridge(), "Android")
        web.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(
                view: WebView,
                request: WebResourceRequest,
            ): WebResourceResponse? = serve(request.url)

            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val url = request.url
                if (url.host == HOST) return false
                // A link out of the page (there are none today) goes to the browser.
                runCatching { startActivity(Intent(Intent.ACTION_VIEW, url)) }
                return true
            }
        }
        web.webChromeClient = object : WebChromeClient() {
            override fun onConsoleMessage(message: ConsoleMessage): Boolean {
                Log.i(TAG, "page: ${message.message()} (${message.sourceId()}:${message.lineNumber()})")
                return true
            }
        }
        setContentView(web)
        pendingUri = intentUri(intent)
        web.loadUrl("https://$HOST/web/index.html")
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val uri = intentUri(intent) ?: return
        if (pageReady) openUri(uri, persist = false) else pendingUri = uri
    }

    @Deprecated("The page decides what back means; see rbx_back.")
    override fun onBackPressed() {
        if (!pageReady) {
            @Suppress("DEPRECATION")
            super.onBackPressed()
            return
        }
        web.evaluateJavascript("window.rbxBack ? window.rbxBack() : false") { handled ->
            if (handled != "true" && !isFinishing) finish()
        }
    }

    // A page nobody sees does no work: WebView.onPause stops its animations
    // and tells it it's hidden (the page then skips type checks). Not
    // pauseTimers, which would also freeze the sign-in page's WebView.
    override fun onPause() {
        super.onPause()
        web.onPause()
    }

    override fun onResume() {
        super.onResume()
        web.onResume()
    }

    override fun onDestroy() {
        io.shutdown()
        net.shutdownNow()
        web.destroy()
        super.onDestroy()
    }

    @Deprecated("Activity results for the picker and \"save as\".")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
        val uri = data?.data
        when (requestCode) {
            REQUEST_OPEN -> {
                if (resultCode == RESULT_OK && uri != null) openUri(uri, persist = true)
            }
            REQUEST_LOGIN -> {
                val cookie = data?.getStringExtra(LoginActivity.EXTRA_COOKIE)
                if (resultCode == RESULT_OK && !cookie.isNullOrEmpty()) cloudConnect(Accounts.KIND_COOKIE, cookie)
            }
            REQUEST_CREATE -> {
                val bytes = saveBytes
                saveBytes = null
                if (resultCode != RESULT_OK || uri == null || bytes == null) {
                    js("rbxSaved(false, '', '', false)")
                    return
                }
                takePermission(uri, write = true)
                io.execute {
                    val result = runCatching { write(uri, bytes) }
                    val name = displayName(uri) ?: "file"
                    runOnUiThread {
                        result.fold(
                            onSuccess = {
                                currentUri = uri
                                remember(uri, name, bytes.size.toLong())
                                js("rbxSaved(true, ${quote(name)}, '', true)")
                            },
                            onFailure = {
                                Log.w(TAG, "save as $uri", it)
                                js("rbxSaved(false, '', ${quote(it.message ?: it.toString())}, false)")
                            },
                        )
                    }
                }
            }
        }
    }

    // ---- serving the page ------------------------------------------------

    private fun serve(url: Uri): WebResourceResponse? {
        if (url.host != HOST) return null
        val path = url.path ?: return notFound()
        if (path == "/doc/current") {
            val bytes = current ?: return notFound()
            // The page asks once per file (and keeps what it parsed): don't
            // hold a copy of a big place for the rest of the session.
            current = null
            return response("application/octet-stream", ByteArrayInputStream(bytes))
        }
        val asset = path.trimStart('/')
        if (!asset.startsWith("web/") || asset.contains("..")) return notFound()
        return try {
            response(mimeFor(asset), assets.open(asset))
        } catch (_: FileNotFoundException) {
            notFound()
        }
    }

    private fun response(mime: String, body: InputStream): WebResourceResponse =
        WebResourceResponse(mime, null, 200, "OK", mapOf("Cache-Control" to "no-store"), body)

    private fun notFound(): WebResourceResponse =
        WebResourceResponse("text/plain", "utf-8", 404, "Not Found", emptyMap(), ByteArrayInputStream(ByteArray(0)))

    private fun mimeFor(path: String): String = when (path.substringAfterLast('.', "")) {
        "html" -> "text/html"
        "js", "mjs" -> "text/javascript"
        "css" -> "text/css"
        // `instantiateStreaming` refuses anything else.
        "wasm" -> "application/wasm"
        "ttf" -> "font/ttf"
        "svg" -> "image/svg+xml"
        "json" -> "application/json"
        "luau", "txt" -> "text/plain"
        else -> "application/octet-stream"
    }

    // ---- opening files ---------------------------------------------------

    @Suppress("DEPRECATION")
    private fun intentUri(intent: Intent?): Uri? {
        intent ?: return null
        return when (intent.action) {
            Intent.ACTION_VIEW -> intent.data
            Intent.ACTION_SEND -> intent.getParcelableExtra(Intent.EXTRA_STREAM) as? Uri
            else -> null
        }
    }

    /**
     * Reads [uri] off the main thread and hands it to the page.
     * [persist]: the picker's grant can outlive this process, so the file
     * goes into the recent list; an "open with" grant usually can't.
     */
    private fun openUri(uri: Uri, persist: Boolean) {
        val kept = if (persist) takePermission(uri, write = true) else tryPersist(uri)
        val name = displayName(uri) ?: uri.lastPathSegment?.substringAfterLast('/') ?: "file"
        js("rbxLoading(${quote(name)})")
        io.execute {
            val result = runCatching { read(uri) }
            runOnUiThread {
                result.fold(
                    onSuccess = { bytes ->
                        current = bytes
                        val writable = canWrite(uri)
                        currentUri = if (writable) uri else null
                        if (kept) remember(uri, name, bytes.size.toLong())
                        js("rbxOpenFromHost(${quote(name)}, $writable)")
                    },
                    onFailure = {
                        Log.w(TAG, "open $uri", it)
                        js("rbxOpenFailed(${quote(it.message ?: it.toString())})")
                    },
                )
            }
        }
    }

    private fun read(uri: Uri): ByteArray =
        contentResolver.openInputStream(uri)?.use { it.readBytes() }
            ?: throw FileNotFoundException(uri.toString())

    /**
     * Replaces the file's contents. `"wt"` is the documented truncating
     * mode; some providers only know `"w"` (which on old ones does not
     * truncate, so it is the last resort).
     */
    private fun write(uri: Uri, bytes: ByteArray) {
        var last: Exception? = null
        for (mode in arrayOf("wt", "rwt", "w")) {
            try {
                val stream = contentResolver.openOutputStream(uri, mode) ?: continue
                stream.use { it.write(bytes) }
                return
            } catch (err: IllegalArgumentException) {
                last = err
            } catch (err: FileNotFoundException) {
                last = err
            } catch (err: UnsupportedOperationException) {
                last = err
            }
        }
        throw last ?: FileNotFoundException(uri.toString())
    }

    private fun takePermission(uri: Uri, write: Boolean): Boolean {
        val read = Intent.FLAG_GRANT_READ_URI_PERMISSION
        val both = read or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        if (write && runCatching { contentResolver.takePersistableUriPermission(uri, both) }.isSuccess) return true
        return runCatching { contentResolver.takePersistableUriPermission(uri, read) }.isSuccess
    }

    private fun tryPersist(uri: Uri): Boolean = uri.scheme == "content" && takePermission(uri, write = true)

    /** Whether a plain "save" may write back over [uri]. */
    private fun canWrite(uri: Uri): Boolean {
        if (uri.scheme != "content") return false
        val granted = checkUriPermission(
            uri, Process.myPid(), Process.myUid(), Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
        ) == PackageManager.PERMISSION_GRANTED
        if (!granted) return false
        if (!DocumentsContract.isDocumentUri(this, uri)) return true
        return runCatching {
            contentResolver.query(uri, arrayOf(DocumentsContract.Document.COLUMN_FLAGS), null, null, null)?.use {
                it.moveToFirst() && (it.getInt(0) and DocumentsContract.Document.FLAG_SUPPORTS_WRITE) != 0
            } ?: false
        }.getOrDefault(false)
    }

    private fun displayName(uri: Uri): String? = runCatching {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
    }.getOrNull()

    // ---- recents ---------------------------------------------------------

    private val prefs by lazy { getSharedPreferences("explorer", MODE_PRIVATE) }

    private fun recentList(): JSONArray =
        runCatching { JSONArray(prefs.getString("recents", "[]")) }.getOrDefault(JSONArray())

    private fun remember(uri: Uri, name: String, size: Long) =
        rememberEntry(JSONObject().put("id", uri.toString()).put("name", name).put("size", size))

    /**
     * A place from the account goes into the recent list too: tapping it
     * downloads it again (or offers its local copy) — the page handles ids
     * of this form itself.
     */
    private fun rememberPlace(universe: String, place: String, name: String, size: Long) = rememberEntry(
        JSONObject()
            .put("id", "roblox:$universe:$place")
            .put("name", name)
            .put("size", size)
            .put("universe", universe)
            .put("place", place),
    )

    private fun rememberEntry(entry: JSONObject) {
        val id = entry.optString("id")
        val next = JSONArray()
        next.put(entry.put("time", System.currentTimeMillis()))
        val old = recentList()
        for (i in 0 until old.length()) {
            val item = old.optJSONObject(i) ?: continue
            if (item.optString("id") != id && next.length() < MAX_RECENTS) next.put(item)
        }
        prefs.edit().putString("recents", next.toString()).apply()
        js("rbxRecentsChanged()")
    }

    // ---- local copies of Roblox places -------------------------------------

    private val localSaves by lazy { LocalSaves(java.io.File(filesDir, "local")) }

    private fun localChanged() = js("window.rbxLocalChanged && rbxLocalChanged()")

    private fun localSave(universe: String, place: String, name: String, bytes: ByteArray) {
        io.execute {
            val result = runCatching { localSaves.save(universe, place, name, bytes) }
            localChanged()
            result.fold(
                onSuccess = { js("rbxLocalSaved(true, '')") },
                onFailure = {
                    Log.w(TAG, "local save $place", it)
                    js("rbxLocalSaved(false, ${quote(it.message ?: it.toString())})")
                },
            )
        }
    }

    private fun localOpen(universe: String, place: String) {
        io.execute {
            val result = runCatching { localSaves.read(place) }
            runOnUiThread {
                result.fold(
                    onSuccess = { (info, bytes) ->
                        val name = info.optString("name").ifEmpty { "$place.rbxl" }
                        val owner = info.optString("universe").ifEmpty { universe }
                        current = bytes
                        currentUri = null
                        rememberPlace(owner, place, name, bytes.size.toLong())
                        js("rbxOpenCloud(${quote(name)}, ${quote(owner)}, ${quote(place)}, true)")
                    },
                    onFailure = {
                        Log.w(TAG, "local open $place", it)
                        localChanged()
                        js(
                            "rbxOpenFailed(${quote(L.t("Не удалось открыть локальную копию: ${it.message}", "Couldn't open the local copy: ${it.message}"))})",
                        )
                    },
                )
            }
        }
    }

    private fun forget(id: String) {
        val old = recentList()
        val next = JSONArray()
        for (i in 0 until old.length()) {
            val item = old.optJSONObject(i) ?: continue
            if (item.optString("id") != id) next.put(item)
        }
        prefs.edit().putString("recents", next.toString()).apply()
        runCatching {
            contentResolver.releasePersistableUriPermission(
                Uri.parse(id),
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
        }
        js("rbxRecentsChanged()")
    }

    // ---- the Roblox accounts ---------------------------------------------

    /** Every account; touched only under `synchronized(accounts)`. */
    private val accounts by lazy { Accounts(this) }

    @Volatile
    private var cloudBusy = false

    @Volatile
    private var cloudError = ""

    private fun active(): Accounts.Account? = synchronized(accounts) { accounts.active() }

    /** The page's view of the accounts; see `crates/rbx_explorer/src/cloud.rs`. */
    private fun cloudState(): String = synchronized(accounts) {
        val all = accounts.all()
        val current = accounts.active()
        val list = JSONArray()
        for (account in all) {
            list.put(
                JSONObject()
                    .put("id", account.id)
                    .put("kind", account.kind)
                    .put("label", account.label())
                    .put("active", account.id == current?.id),
            )
        }
        val summary = current?.let { JSONObject(it.summary.toString()) } ?: JSONObject()
        if (current != null && current.isCookie) {
            // The sign-in's own key, if one was added: saving without publishing.
            summary
                .put("hasKey", current.key.isNotEmpty())
                .put("keyName", current.keyInfo.optString("name"))
                .put("keyAll", current.keyInfo.optBoolean("all"))
                .put("keyUniverses", current.keyInfo.optJSONArray("universes") ?: JSONArray())
        }
        summary
            .put("available", true)
            .put("connected", current != null)
            .put("kind", current?.kind ?: "")
            .put("accounts", list)
            .put("busy", cloudBusy)
            .put("error", cloudError)
            .toString()
    }

    private fun cloudChanged() = js("rbxCloudChanged()")

    private fun universeJson(universe: RobloxCloud.Universe, section: String = "", creator: String = ""): JSONObject {
        val places = JSONArray()
        for (place in universe.places) {
            places.put(JSONObject().put("id", place.id).put("name", place.name).put("root", place.root))
        }
        return JSONObject()
            .put("id", universe.id)
            .put("name", universe.name)
            .put("places", places)
            .put("section", section)
            .put("creator", creator)
    }

    /** Asks Roblox what API key [key] may do and what it can see; blocking. */
    private fun summarizeKey(key: String, extra: List<String>): JSONObject {
        val cloud = RobloxCloud(key)
        val info = cloud.introspect()
        val user = cloud.user(info.userId)
        val ids = LinkedHashSet(info.universes)
        ids += extra
        if (info.allUniverses) {
            // Roblox lists no games for a key: find the public ones it may write to.
            ids += cloud.publicGames(info.userId)
            ids += cloud.groupGames(info.userId)
        }
        val universes = JSONArray()
        for (universe in cloud.universes(ids.toList())) universes.put(universeJson(universe))
        return JSONObject()
            .put("keyName", info.name)
            .put("keyAll", info.allUniverses)
            .put("canDownload", info.canDownload)
            .put("canPublish", info.canPublish)
            .put(
                "user",
                user?.let { JSONObject().put("id", it.id).put("name", it.name).put("displayName", it.displayName) },
            )
            .put("universes", universes)
    }

    /**
     * The places of each found game, fetched a few at a time (one request
     * per game), in the games' order.
     */
    private fun withPlaces(cloud: RobloxCloud, found: List<RobloxCloud.Found>): List<RobloxCloud.Universe> {
        if (found.isEmpty()) return emptyList()
        val pool = Executors.newFixedThreadPool(minOf(6, found.size))
        try {
            val futures = found.map { game ->
                pool.submit<RobloxCloud.Universe> {
                    RobloxCloud.Universe(game.id, game.name, runCatching { cloud.placesOf(game) }.getOrDefault(emptyList()))
                }
            }
            return futures.map { it.get() }
        } finally {
            pool.shutdown()
        }
    }

    /** Games by creator, falling back to the older develop API. */
    private fun games(cloud: RobloxCloud, type: String, id: String, archived: Boolean): List<RobloxCloud.Found> =
        runCatching { cloud.search(type, id, archived) }.getOrElse { error ->
            val owner = when (type) {
                "User" -> "user"
                "Group" -> "groups/$id"
                else -> throw error
            }
            cloud.legacyUniverses(owner, archived)
        }

    /** Everything a signed-in session can see; blocking. */
    private fun summarizeCookie(cookie: String, extra: List<String>): JSONObject {
        val cloud = RobloxCloud(cookie, cookie = true)
        val user = cloud.authenticated()
        val seen = HashSet<String>()
        val universes = JSONArray()
        fun add(found: List<RobloxCloud.Found>, section: String, showCreator: Boolean) {
            val fresh = found.filter { seen.add(it.id) }
            val creators = fresh.associate { it.id to it.creator }
            for (universe in withPlaces(cloud, fresh)) {
                val creator = if (showCreator) creators[universe.id].orEmpty() else ""
                universes.put(universeJson(universe, section, creator))
            }
        }
        add(games(cloud, "User", user.id, false), "own", false)
        add(runCatching { cloud.search("Team", user.id, false) }.getOrDefault(emptyList()), "shared", true)
        add(games(cloud, "User", user.id, true), "archived", false)
        add(runCatching { cloud.search("Team", user.id, true) }.getOrDefault(emptyList()), "archived", true)
        val added = extra.filter { it !in seen }
        for (universe in cloud.universes(added)) universes.put(universeJson(universe, "shared"))
        val groups = JSONArray()
        for (group in cloud.manageableGroups()) {
            groups.put(
                JSONObject().put("id", group.id).put("name", group.name).put("loaded", false).put("universes", JSONArray()),
            )
        }
        return JSONObject()
            .put("keyName", "")
            .put("canDownload", true)
            .put("canPublish", true)
            .put("user", JSONObject().put("id", user.id).put("name", user.name).put("displayName", user.displayName))
            .put("universes", universes)
            .put("groups", groups)
    }

    private fun summarize(account: Accounts.Account): JSONObject =
        if (account.isCookie) summarizeCookie(account.secret, account.extra) else summarizeKey(account.secret, account.extra)

    /**
     * Runs [work] on the network thread with the busy flag up; a [CloudError]
     * (or anything else) lands in the account screen's error banner.
     */
    private fun cloudTask(work: () -> Unit) {
        if (cloudBusy) return
        cloudBusy = true
        cloudError = ""
        cloudChanged()
        net.execute {
            val result = runCatching(work)
            cloudBusy = false
            result.exceptionOrNull()?.let {
                Log.w(TAG, "roblox", it)
                cloudError = it.message ?: it.toString()
            }
            cloudChanged()
        }
    }

    private fun cloudConnect(kind: String, secret: String) = cloudTask {
        val summary = if (kind == Accounts.KIND_COOKIE) {
            summarizeCookie(secret, emptyList())
        } else {
            summarizeKey(secret, emptyList())
        }
        synchronized(accounts) { accounts.add(kind, secret, summary) }
    }

    /**
     * Gives the active sign-in an API key of its own, so it can save without
     * publishing. The key must belong to the same Roblox user and may write
     * places.
     */
    private fun cloudAttachKey(key: String) {
        val account = active()?.takeIf { it.isCookie } ?: return
        cloudTask {
            val info = RobloxCloud(key).introspect()
            if (!info.canPublish) {
                throw CloudError(
                    L.t(
                        "У ключа нет разрешения universe-places → Write. Добавьте его ключу в Creator Dashboard.",
                        "The key lacks the universe-places → Write permission. Add it to the key in Creator Dashboard.",
                    ),
                )
            }
            val owner = account.userId()
            if (info.userId.isNotEmpty() && owner.isNotEmpty() && info.userId != owner) {
                throw CloudError(
                    L.t(
                        "Этот ключ создан другим аккаунтом Roblox (ID ${info.userId}). Создайте ключ, войдя в ${account.label()}.",
                        "This key was made by another Roblox account (ID ${info.userId}). Make a key while signed in as ${account.label()}.",
                    ),
                )
            }
            synchronized(accounts) {
                account.key = key
                account.keyInfo = JSONObject()
                    .put("name", info.name)
                    .put("all", info.allUniverses)
                    .put("universes", JSONArray(info.universes))
                accounts.save()
            }
        }
    }

    private fun cloudDetachKey() {
        synchronized(accounts) {
            val account = accounts.active()?.takeIf { it.isCookie } ?: return
            account.key = ""
            account.keyInfo = JSONObject()
            accounts.save()
        }
        cloudChanged()
    }

    /** Re-reads the active account; a group the user had open stays loaded. */
    private fun cloudRefresh() {
        val account = active() ?: return
        cloudTask {
            val summary = summarize(account)
            synchronized(accounts) {
                val old = account.summary.optJSONArray("groups")
                val fresh = summary.optJSONArray("groups")
                if (old != null && fresh != null) {
                    for (i in 0 until fresh.length()) {
                        val group = fresh.optJSONObject(i) ?: continue
                        val before = (0 until old.length()).mapNotNull { old.optJSONObject(it) }
                            .firstOrNull { it.optString("id") == group.optString("id") && it.optBoolean("loaded") }
                        if (before != null) {
                            group.put("loaded", true).put("universes", before.optJSONArray("universes") ?: JSONArray())
                        }
                    }
                }
                account.summary = summary
                accounts.save()
            }
        }
    }

    /** Fetches the games of group [id] for the active (signed-in) account. */
    private fun cloudGroup(id: String) {
        val account = active()?.takeIf { it.isCookie } ?: return
        cloudTask {
            val cloud = RobloxCloud(account.secret, cookie = true)
            val list = JSONArray()
            val live = games(cloud, "Group", id, false)
            for (universe in withPlaces(cloud, live)) list.put(universeJson(universe, "own"))
            val archived = runCatching { games(cloud, "Group", id, true) }.getOrDefault(emptyList())
                .filter { game -> live.none { it.id == game.id } }
            for (universe in withPlaces(cloud, archived)) list.put(universeJson(universe, "archived"))
            synchronized(accounts) {
                val groups = account.summary.optJSONArray("groups") ?: return@synchronized
                for (i in 0 until groups.length()) {
                    val group = groups.optJSONObject(i) ?: continue
                    if (group.optString("id") == id) group.put("loaded", true).put("universes", list)
                }
                accounts.save()
            }
        }
    }

    private fun cloudAddPlace(placeId: String) {
        val account = active() ?: return
        cloudTask {
            val universe = RobloxCloud(account.secret, account.isCookie).universeOf(placeId)
            synchronized(accounts) { if (universe !in account.extra) account.extra += universe }
            val summary = summarize(account)
            synchronized(accounts) {
                account.summary = summary
                accounts.save()
            }
        }
    }

    private fun cloudSwitch(id: String) {
        synchronized(accounts) { accounts.setActive(id) }
        cloudError = ""
        cloudChanged()
    }

    /** Removes the active account from the phone (the others stay). */
    private fun cloudDisconnect() {
        synchronized(accounts) { accounts.active()?.let { accounts.remove(it.id) } }
        cloudError = ""
        cloudChanged()
    }

    /** Opens roblox.com's sign-in page; [LoginActivity] hands back the session. */
    private fun cloudLogin() {
        runCatching { startActivityForResult(Intent(this, LoginActivity::class.java), REQUEST_LOGIN) }
            .onFailure { cloudError = L.t("Не удалось открыть вход: ${it.message}", "Couldn't open the sign-in: ${it.message}"); cloudChanged() }
    }

    private fun cloudOpen(universe: String, place: String, name: String) {
        val account = active()
        if (account == null) {
            js("rbxOpenFailed(${quote(L.t("Аккаунт Roblox не подключён", "No Roblox account is connected"))})")
            return
        }
        net.execute {
            val result = runCatching { RobloxCloud(account.secret, account.isCookie).download(place) }
            runOnUiThread {
                result.fold(
                    onSuccess = { bytes ->
                        current = bytes
                        // Not a file: "save" goes back to Roblox, never over a file.
                        currentUri = null
                        rememberPlace(universe, place, name, bytes.size.toLong())
                        js("rbxOpenCloud(${quote(name)}, ${quote(universe)}, ${quote(place)}, false)")
                    },
                    onFailure = {
                        Log.w(TAG, "download $place", it)
                        js("rbxOpenFailed(${quote(it.message ?: it.toString())})")
                    },
                )
            }
        }
    }

    /**
     * Uploads [bytes] to the place, then — when [title] or [description]
     * isn't blank — gives the new version those notes. Notes that fail
     * don't undo the upload: the page hears about them separately.
     */
    private fun cloudUpload(
        universe: String,
        place: String,
        bytes: ByteArray,
        xml: Boolean,
        publish: Boolean,
        title: String,
        description: String,
    ) {
        val account = active()
        if (account == null) {
            js("rbxCloudUploaded(false, 0, ${quote(L.t("Аккаунт Roblox не подключён", "No Roblox account is connected"))}, '')")
            return
        }
        net.execute {
            val cloud = RobloxCloud(account.secret, account.isCookie)
            val result = runCatching {
                when {
                    // A sign-in with its own key: the key saves (and publishes, with
                    // an exact version number); the session stays for the rest.
                    account.isCookie && account.keyCovers(universe) -> try {
                        RobloxCloud(account.key).upload(universe, place, bytes, xml, publish)
                    } catch (error: CloudError) {
                        // A game the key can't reach (someone else's, shared with
                        // you): publishing still works through the session.
                        if (publish && error.code in setOf(401, 403, 404)) cloud.upload(universe, place, bytes, xml, true) else throw error
                    }
                    account.isCookie && !publish -> throw CloudError(
                        if (account.key.isEmpty()) {
                            L.t(
                                "Сохранять без публикации можно только с API-ключом: добавьте ключ к этому аккаунту.",
                                "Saving without publishing needs an API key: add one to this account.",
                            )
                        } else {
                            L.t(
                                "API-ключ этого аккаунта не даёт доступа к этой игре. Добавьте её в разрешение universe-places ключа или снимите «Restrict by Experience».",
                                "This account's API key has no access to this game. Add it to the key's universe-places permission or turn off “Restrict by Experience”.",
                            )
                        },
                    )
                    else -> cloud.upload(universe, place, bytes, xml, publish)
                }
            }
            result.fold(
                onSuccess = { uploaded ->
                    var version = uploaded
                    var notesError = ""
                    if (title.isNotBlank() || description.isNotBlank()) {
                        runCatching { cloud.saveNotes(place, version, title.trim(), description.trim()) }.fold(
                            onSuccess = { version = it },
                            onFailure = {
                                Log.w(TAG, "notes $place", it)
                                notesError = it.message ?: it.toString()
                            },
                        )
                    }
                    js("rbxCloudUploaded(true, $version, '', ${quote(notesError)})")
                },
                onFailure = {
                    Log.w(TAG, "upload $place", it)
                    js("rbxCloudUploaded(false, 0, ${quote(it.message ?: it.toString())}, '')")
                },
            )
        }
    }

    // ---- system bars -----------------------------------------------------

    private fun setBars(dark: Boolean, color: String? = null) {
        val fallback = Color.parseColor(if (dark) "#10140f" else "#f7fbf1")
        val surface = color?.let { runCatching { Color.parseColor(it) }.getOrNull() } ?: fallback
        @Suppress("DEPRECATION")
        window.statusBarColor = surface
        @Suppress("DEPRECATION")
        window.navigationBarColor = surface
        web.setBackgroundColor(surface)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            window.insetsController?.setSystemBarsAppearance(if (dark) 0 else light, light)
        } else {
            @Suppress("DEPRECATION")
            val flags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
            @Suppress("DEPRECATION")
            val now = window.decorView.systemUiVisibility
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = if (dark) now and flags.inv() else now or flags
        }
    }

    // ---- page calls ------------------------------------------------------

    private fun js(code: String) {
        runOnUiThread { if (pageReady) web.evaluateJavascript(code, null) }
    }

    private fun quote(text: String): String = JSONObject.quote(text)

    /**
     * `window.Android`. Called on a WebView binder thread, in the order the
     * page makes the calls; anything touching the UI posts to it.
     */
    inner class Bridge {
        @JavascriptInterface
        fun ready() = runOnUiThread {
            pageReady = true
            pendingUri?.let { openUri(it, persist = false) }
            pendingUri = null
            // Pick up games added or permissions changed since last time.
            net.execute { if (active() != null) runOnUiThread { cloudRefresh() } }
        }

        @JavascriptInterface
        fun pick() = runOnUiThread {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                // Roblox files have no MIME type of their own: show everything.
                type = "*/*"
                addFlags(
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or
                        Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                        Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION,
                )
            }
            @Suppress("DEPRECATION")
            runCatching { startActivityForResult(intent, REQUEST_OPEN) }
                .onFailure { js("rbxOpenFailed(${quote(L.t("Нет приложения для выбора файлов", "No app to pick files"))})") }
        }

        @JavascriptInterface
        fun saveBegin() {
            saveBuffer = ByteArrayOutputStream()
        }

        @JavascriptInterface
        fun saveChunk(base64: String) {
            saveBuffer.write(Base64.decode(base64, Base64.DEFAULT))
        }

        @JavascriptInterface
        fun saveCommit(name: String, overwrite: Boolean) {
            val bytes = saveBuffer.toByteArray()
            saveBuffer = ByteArrayOutputStream()
            runOnUiThread {
                val target = currentUri
                if (overwrite && target != null) {
                    io.execute {
                        val result = runCatching { write(target, bytes) }
                        runOnUiThread {
                            result.fold(
                                onSuccess = {
                                    remember(target, name, bytes.size.toLong())
                                    js("rbxSaved(true, ${quote(name)}, '', true)")
                                },
                                onFailure = {
                                    Log.w(TAG, "save $target", it)
                                    js("rbxSaved(false, '', ${quote(it.message ?: it.toString())}, false)")
                                },
                            )
                        }
                    }
                    return@runOnUiThread
                }
                saveBytes = bytes
                val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    // Scripts (.lua/.luau) go as octet-stream too: with
                    // text/plain some providers would make it "name.luau.txt".
                    type = if (name.endsWith(".rbxlx") || name.endsWith(".rbxmx")) "application/xml" else "application/octet-stream"
                    putExtra(Intent.EXTRA_TITLE, name)
                }
                @Suppress("DEPRECATION")
                runCatching { startActivityForResult(intent, REQUEST_CREATE) }.onFailure {
                    saveBytes = null
                    js("rbxSaved(false, '', ${quote(L.t("Нет приложения для сохранения файлов", "No app to save files"))}, false)")
                }
            }
        }

        @JavascriptInterface
        fun recents(): String = recentList().toString()

        @JavascriptInterface
        fun openRecent(id: String) = runOnUiThread {
            val uri = Uri.parse(id)
            val held = contentResolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission }
            if (!held) {
                forget(id)
                js("rbxOpenFailed(${quote(L.t("Нет доступа к файлу — откройте его заново", "No access to the file — open it again"))})")
                return@runOnUiThread
            }
            val name = displayName(uri)
            if (name == null) {
                forget(id)
                js("rbxOpenFailed(${quote(L.t("Файл больше не найден", "The file is gone"))})")
                return@runOnUiThread
            }
            openUri(uri, persist = true)
        }

        @JavascriptInterface
        fun setBars(dark: Boolean) = runOnUiThread { this@MainActivity.setBars(dark) }

        /** The bars in the page's own surface colour (custom colours). */
        @JavascriptInterface
        fun setBarsColor(dark: Boolean, color: String) = runOnUiThread { this@MainActivity.setBars(dark, color) }

        /** The page's interface language, for the app's own messages. */
        @JavascriptInterface
        fun setLang(code: String) = L.save(this@MainActivity, code)

        @JavascriptInterface
        fun copy(text: String) = runOnUiThread {
            val clipboard = getSystemService(ClipboardManager::class.java)
            // A whole long script can be more than the system clipboard
            // takes in one go (about a megabyte): say so instead of crashing.
            runCatching { clipboard?.setPrimaryClip(ClipData.newPlainText("RobloxExplorer", text)) }.onFailure {
                Log.w(TAG, "copy ${text.length} chars", it)
                Toast.makeText(
                    this@MainActivity,
                    L.t("Слишком много текста для буфера обмена — выделите часть", "Too much text for the clipboard — select a part"),
                    Toast.LENGTH_LONG,
                ).show()
            }
        }

        @JavascriptInterface
        fun exit() = runOnUiThread { if (!isFinishing) finish() }

        /** Links out of the app (Creator Dashboard): https only, to the browser. */
        @JavascriptInterface
        fun openUrl(url: String) = runOnUiThread {
            val uri = Uri.parse(url)
            if (uri.scheme == "https") runCatching { startActivity(Intent(Intent.ACTION_VIEW, uri)) }
        }

        @JavascriptInterface
        fun cloudState(): String = this@MainActivity.cloudState()

        @JavascriptInterface
        fun cloudConnect(key: String) = runOnUiThread { this@MainActivity.cloudConnect(Accounts.KIND_KEY, key.trim()) }

        @JavascriptInterface
        fun cloudConnectCookie(cookie: String) = runOnUiThread {
            this@MainActivity.cloudConnect(Accounts.KIND_COOKIE, LoginActivity.cleanCookie(cookie))
        }

        @JavascriptInterface
        fun cloudLogin() = runOnUiThread { this@MainActivity.cloudLogin() }

        /** Adds an API key to the active sign-in (saving without publishing). */
        @JavascriptInterface
        fun cloudAttachKey(key: String) = runOnUiThread { this@MainActivity.cloudAttachKey(key.trim()) }

        @JavascriptInterface
        fun cloudDetachKey() = runOnUiThread { this@MainActivity.cloudDetachKey() }

        @JavascriptInterface
        fun cloudSwitch(id: String) = runOnUiThread { this@MainActivity.cloudSwitch(id) }

        @JavascriptInterface
        fun cloudGroup(id: String) = runOnUiThread { this@MainActivity.cloudGroup(id) }

        @JavascriptInterface
        fun cloudDisconnect() = runOnUiThread { this@MainActivity.cloudDisconnect() }

        @JavascriptInterface
        fun cloudRefresh() = runOnUiThread { this@MainActivity.cloudRefresh() }

        @JavascriptInterface
        fun cloudAddPlace(place: String) = runOnUiThread { this@MainActivity.cloudAddPlace(place) }

        @JavascriptInterface
        fun cloudOpen(universe: String, place: String, name: String) =
            runOnUiThread { this@MainActivity.cloudOpen(universe, place, name) }

        /** The local copies of Roblox places, as JSON (see [LocalSaves]). */
        @JavascriptInterface
        fun localSaves(): String = this@MainActivity.localSaves.list().toString()

        /** Keeps what `saveBegin`/`saveChunk` staged as [place]'s local copy. */
        @JavascriptInterface
        fun localSave(universe: String, place: String, name: String) {
            val bytes = saveBuffer.toByteArray()
            saveBuffer = ByteArrayOutputStream()
            this@MainActivity.localSave(universe, place, name, bytes)
        }

        @JavascriptInterface
        fun localOpen(universe: String, place: String) = runOnUiThread { this@MainActivity.localOpen(universe, place) }

        @JavascriptInterface
        fun localDiscard(place: String) {
            io.execute {
                this@MainActivity.localSaves.discard(place)
                localChanged()
            }
        }

        /** Uploads what `saveBegin`/`saveChunk` staged. */
        @JavascriptInterface
        fun cloudUpload(universe: String, place: String, xml: Boolean, publish: Boolean) =
            cloudUploadNotes(universe, place, xml, publish, "", "")

        /** [cloudUpload], then the new version gets a name and notes. */
        @JavascriptInterface
        fun cloudUploadNotes(universe: String, place: String, xml: Boolean, publish: Boolean, title: String, description: String) {
            val bytes = saveBuffer.toByteArray()
            saveBuffer = ByteArrayOutputStream()
            runOnUiThread { this@MainActivity.cloudUpload(universe, place, bytes, xml, publish, title, description) }
        }
    }

    companion object {
        private const val TAG = "RbxExplorer"

        /** The reserved WebView asset host: never resolves on the network. */
        private const val HOST = "appassets.androidplatform.net"
        private const val REQUEST_OPEN = 1
        private const val REQUEST_CREATE = 2
        private const val REQUEST_LOGIN = 3
        private const val MAX_RECENTS = 12
    }
}
