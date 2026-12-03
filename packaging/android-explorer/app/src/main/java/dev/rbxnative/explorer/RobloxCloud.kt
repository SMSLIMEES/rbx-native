package dev.rbxnative.explorer

import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.zip.GZIPInputStream

/** A failure worth showing the user as is; [code] is Roblox's HTTP status, if any. */
class CloudError(message: String, val code: Int = 0) : Exception(message)

/**
 * Roblox's web APIs, as far as the app needs them. Blocking: call off the
 * main thread.
 *
 * Two ways to sign in. An Open Cloud API key (`x-api-key`): Roblox's
 * official route for third-party apps, the only one that can save a place
 * without publishing it, but a key sees only the games it was granted. Or
 * a signed-in session ([cookie]: the `.ROBLOSECURITY` cookie, as Studio
 * and Rojo use it): sees everything the user does — their games, private
 * and archived ones, games shared with them and their groups' games — and
 * uploads through the same endpoint as Studio's "publish". The names of
 * games and places come from Roblox's public endpoints where they can.
 */
class RobloxCloud(private val secret: String, private val cookie: Boolean = false) {

    /** The CSRF token Roblox's cookie endpoints hand out on a first 403. */
    private var csrf = ""

    /** What the key may do, from `POST /api-keys/v1/introspect`. */
    data class KeyInfo(
        val name: String,
        val userId: String,
        /** Universes the place-writing scope is limited to; empty with [allUniverses]. */
        val universes: List<String>,
        val allUniverses: Boolean,
        val canPublish: Boolean,
        val canDownload: Boolean,
    )

    data class Place(val id: String, val name: String, val root: Boolean)
    data class Universe(val id: String, val name: String, val places: List<Place>)
    data class User(val id: String, val name: String, val displayName: String)

    /** A game found by a search: [creator] is who made it. */
    data class Found(val id: String, val name: String, val root: String, val creator: String)
    data class GroupInfo(val id: String, val name: String)

    // ---- signed in with a cookie ---------------------------------------------

    /** Who the session belongs to; fails when it has ended. */
    fun authenticated(): User {
        val response = request("GET", "https://users.roblox.com/v1/users/authenticated")
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    401, 403 -> L.t("Roblox не принял вход: сеанс закончился или cookie скопирован не целиком. Войдите снова.", "Roblox didn't accept the sign-in: the session ended or the cookie wasn't copied in full. Sign in again.")
                    else -> failure(response)
                },
            )
        }
        val json = response.json()
        val id = json.opt("id")?.toString().orEmpty()
        if (id.isEmpty() || id == "null") throw CloudError(L.t("Roblox не сообщил, чей это аккаунт.", "Roblox didn't say whose account this is."))
        return User(id, json.optString("name"), json.optString("displayName"))
    }

    /**
     * Games by creator, newest first, as Creator Hub lists them:
     * [creatorType] `User` (the user's own), `Team` (shared with the user:
     * their collaborations) or `Group`. [archived]: only archived games
     * (true), only live ones (false).
     */
    fun search(creatorType: String, targetId: String, archived: Boolean): List<Found> {
        val out = ArrayList<Found>()
        var cursor = ""
        var pages = 0
        while (pages++ < 10) {
            val url = "https://apis.roblox.com/universes/v1/search?CreatorType=$creatorType&CreatorTargetId=$targetId" +
                "&IsArchived=$archived&Surface=CreatorHubCreations&PageSize=50&SortParam=LastUpdated&SortOrder=Desc" +
                if (cursor.isEmpty()) "" else "&Cursor=" + URLEncoder.encode(cursor, "UTF-8")
            val response = request("GET", url)
            if (response.code != 200) {
                if (pages == 1) throw CloudError(L.t("Не удалось получить список игр (${response.code})${detail(response)}.", "Couldn't get the list of games (${response.code})${detail(response)}."))
                break
            }
            val json = response.json()
            val data = json.optJSONArray("data") ?: JSONArray()
            for (i in 0 until data.length()) {
                val game = data.optJSONObject(i) ?: continue
                val id = game.opt("id")?.toString() ?: continue
                val creator = game.optJSONObject("creator")?.optString("name").orEmpty()
                    .ifEmpty { game.optString("creatorName") }
                out += Found(id, game.optString("name"), game.opt("rootPlaceId")?.toString().orEmpty(), creator)
            }
            cursor = json.optString("nextPageCursor").takeIf { it.isNotEmpty() && it != "null" } ?: break
        }
        return out
    }

    /**
     * The same from the older develop API, in case the search above is
     * refused: `user` or `groups/{id}` universes. Archived games are
     * filtered by their flag.
     */
    fun legacyUniverses(owner: String, archived: Boolean): List<Found> {
        val out = ArrayList<Found>()
        var cursor = ""
        var pages = 0
        while (pages++ < 10) {
            val url = "https://develop.roblox.com/v1/$owner/universes?limit=50&sortOrder=Desc" +
                if (cursor.isEmpty()) "" else "&cursor=" + URLEncoder.encode(cursor, "UTF-8")
            val response = request("GET", url)
            if (response.code != 200) {
                if (pages == 1) throw CloudError(L.t("Не удалось получить список игр (${response.code})${detail(response)}.", "Couldn't get the list of games (${response.code})${detail(response)}."))
                break
            }
            val json = response.json()
            val data = json.optJSONArray("data") ?: JSONArray()
            for (i in 0 until data.length()) {
                val game = data.optJSONObject(i) ?: continue
                if (game.optBoolean("isArchived", false) != archived) continue
                val id = game.opt("id")?.toString() ?: continue
                out += Found(id, game.optString("name"), game.opt("rootPlaceId")?.toString().orEmpty(), "")
            }
            cursor = json.optString("nextPageCursor").takeIf { it.isNotEmpty() && it != "null" } ?: break
        }
        return out
    }

    /** Groups where the user may edit games. */
    fun manageableGroups(): List<GroupInfo> {
        val response = request("GET", "https://develop.roblox.com/v1/user/groups/canmanage")
        if (response.code != 200) return emptyList()
        val data = response.json().optJSONArray("data") ?: return emptyList()
        return (0 until data.length()).mapNotNull { i ->
            val group = data.optJSONObject(i) ?: return@mapNotNull null
            val id = group.opt("id")?.toString() ?: return@mapNotNull null
            GroupInfo(id, group.optString("name"))
        }
    }

    /** The places of a found game, start place first. */
    fun placesOf(found: Found): List<Place> = places(found.id, found.root)

    fun introspect(): KeyInfo {
        val response = request(
            "POST", "https://apis.roblox.com/api-keys/v1/introspect",
            body = JSONObject().put("apiKey", secret).toString().toByteArray(),
            contentType = "application/json", auth = false,
        )
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    400, 401, 404 -> L.t("Roblox не принял ключ. Проверьте, что он скопирован целиком.", "Roblox didn't accept the key. Check that it was copied in full.")
                    403 -> L.t("Roblox не пускает с этим ключом${detail(response)}. Если у ключа ограничены IP-адреса, снимите ограничение.", "Roblox refuses this key${detail(response)}. If the key is limited to IP addresses, lift the limit.")
                    else -> failure(response)
                },
            )
        }
        val json = response.json()
        if (!json.optBoolean("enabled", true)) throw CloudError(L.t("Ключ выключен в Creator Dashboard. Включите его (Enable Key) и попробуйте снова.", "The key is disabled in Creator Dashboard. Enable it (Enable Key) and try again."))
        if (json.optBoolean("expired", false)) throw CloudError(L.t("Срок действия ключа истёк. Продлите его в Creator Dashboard или создайте новый.", "The key has expired. Extend it in Creator Dashboard or create a new one."))
        val universes = linkedSetOf<String>()
        var all = false
        var publish = false
        var download = false
        val scopes = json.optJSONArray("scopes") ?: JSONArray()
        for (i in 0 until scopes.length()) {
            val scope = scopes.optJSONObject(i) ?: continue
            val operations = strings(scope.optJSONArray("operations"))
            when (scope.optString("name")) {
                "universe-places" -> if ("write" in operations) {
                    publish = true
                    for (id in strings(scope.optJSONArray("universeIds"))) {
                        if (id == "*") all = true else universes += id
                    }
                }
                "legacy-asset" -> if ("manage" in operations) download = true
            }
        }
        return KeyInfo(
            name = json.optString("name"),
            userId = json.opt("authorizedUserId")?.toString().orEmpty(),
            universes = universes.toList(),
            allUniverses = all,
            canPublish = publish,
            canDownload = download,
        )
    }

    /** The user's public profile (no key needed). */
    fun user(userId: String): User? {
        if (userId.isEmpty()) return null
        val response = runCatching { request("GET", "https://users.roblox.com/v1/users/$userId", auth = false) }.getOrNull()
        if (response == null || response.code != 200) return User(userId, "", "")
        val json = response.json()
        return User(userId, json.optString("name"), json.optString("displayName"))
    }

    /** The user's public games, for a key that may write to all of them. */
    fun publicGames(userId: String): List<String> {
        if (userId.isEmpty()) return emptyList()
        val response = runCatching {
            request("GET", "https://games.roblox.com/v2/users/$userId/games?accessFilter=Public&limit=50&sortOrder=Asc", auth = false)
        }.getOrNull() ?: return emptyList()
        if (response.code != 200) return emptyList()
        val data = response.json().optJSONArray("data") ?: return emptyList()
        return (0 until data.length()).mapNotNull { data.optJSONObject(it)?.opt("id")?.toString() }
    }

    /**
     * Public games of the groups where the user has a role above a plain
     * member — the groups whose games an unrestricted key may write to.
     * Roblox gives a key no list of games, so private ones can't be found
     * this way.
     */
    fun groupGames(userId: String): List<String> {
        if (userId.isEmpty()) return emptyList()
        val roles = runCatching {
            request("GET", "https://groups.roblox.com/v1/users/$userId/groups/roles", auth = false)
        }.getOrNull()?.takeIf { it.code == 200 }?.json()?.optJSONArray("data") ?: return emptyList()
        val groups = (0 until roles.length()).mapNotNull { index ->
            val entry = roles.optJSONObject(index) ?: return@mapNotNull null
            val rank = entry.optJSONObject("role")?.optInt("rank", 0) ?: 0
            entry.optJSONObject("group")?.opt("id")?.toString()?.takeIf { rank > 1 }
        }.take(MAX_GROUPS)
        val ids = mutableListOf<String>()
        for (group in groups) {
            val response = runCatching {
                request("GET", "https://games.roblox.com/v2/groups/$group/games?accessFilter=Public&limit=50&sortOrder=Asc", auth = false)
            }.getOrNull()?.takeIf { it.code == 200 } ?: continue
            val data = response.json().optJSONArray("data") ?: continue
            for (index in 0 until data.length()) data.optJSONObject(index)?.opt("id")?.toString()?.let(ids::add)
        }
        return ids
    }

    /** Names and places of [ids], in that order. Missing names stay empty. */
    fun universes(ids: List<String>): List<Universe> {
        if (ids.isEmpty()) return emptyList()
        val names = HashMap<String, Pair<String, String>>()
        for (batch in ids.chunked(50)) {
            val response = runCatching {
                request("GET", "https://games.roblox.com/v1/games?universeIds=${batch.joinToString(",")}", auth = false)
            }.getOrNull()
            if (response == null || response.code != 200) continue
            val data = response.json().optJSONArray("data") ?: continue
            for (i in 0 until data.length()) {
                val game = data.optJSONObject(i) ?: continue
                names[game.opt("id").toString()] = game.optString("name") to game.opt("rootPlaceId")?.toString().orEmpty()
            }
        }
        return ids.map { id ->
            var (name, root) = names[id] ?: ("" to "")
            if (name.isEmpty()) {
                // Private games are not in the public list; Open Cloud knows them.
                runCatching { request("GET", "https://apis.roblox.com/cloud/v2/universes/$id") }.getOrNull()
                    ?.takeIf { it.code == 200 }?.json()?.let { json ->
                        name = json.optString("displayName")
                        root = json.optString("rootPlace").substringAfterLast('/')
                    }
            }
            Universe(id, name, places(id, root))
        }
    }

    private fun places(universe: String, root: String): List<Place> {
        val out = ArrayList<Place>()
        var cursor = ""
        var pages = 0
        while (pages++ < 10) {
            val url = "https://develop.roblox.com/v1/universes/$universe/places?limit=100&sortOrder=Asc" +
                if (cursor.isEmpty()) "" else "&cursor=" + URLEncoder.encode(cursor, "UTF-8")
            val response = runCatching { request("GET", url, auth = cookie) }.getOrNull()
            if (response == null || response.code != 200) break
            val json = response.json()
            val data = json.optJSONArray("data") ?: JSONArray()
            for (i in 0 until data.length()) {
                val place = data.optJSONObject(i) ?: continue
                val id = place.opt("id")?.toString() ?: continue
                out += Place(id, place.optString("name"), id == root)
            }
            cursor = json.optString("nextPageCursor").takeIf { it.isNotEmpty() && it != "null" } ?: break
        }
        if (out.isEmpty() && root.isNotEmpty()) out += Place(root, "", true)
        return out.rootFirst()
    }

    private fun List<Place>.rootFirst(): List<Place> = sortedByDescending { it.root }

    /** The universe a place belongs to (no key needed). */
    fun universeOf(placeId: String): String {
        val response = request("GET", "https://apis.roblox.com/universes/v1/places/$placeId/universe", auth = false)
        val id = if (response.code == 200) response.json().opt("universeId")?.toString() else null
        if (id.isNullOrEmpty() || id == "null") throw CloudError(L.t("Плейс $placeId не найден.", "Place $placeId not found."))
        return id
    }

    /**
     * The place's current saved version, as a place file.
     * Asset Delivery answers with a short-lived CDN link; the file there may
     * be gzipped.
     */
    fun download(placeId: String): ByteArray {
        val response = if (cookie) {
            request("GET", "https://assetdelivery.roblox.com/v2/assetId/$placeId")
        } else {
            request("GET", "https://apis.roblox.com/asset-delivery-api/v1/assetId/$placeId")
        }
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    401 -> if (cookie) L.t("Сеанс Roblox закончился — войдите снова.", "The Roblox session ended — sign in again.") else L.t("Roblox не принял ключ${detail(response)}.", "Roblox didn't accept the key${detail(response)}.")
                    403 -> if (cookie) {
                        L.t("Roblox не дал скачать этот плейс${detail(response)}. Скачивать можно только плейсы, которые вам разрешено редактировать.", "Roblox didn't let you download this place${detail(response)}. You can only download places you may edit.")
                    } else {
                        L.t("Ключу не разрешено скачивать этот плейс${detail(response)}. Добавьте ключу разрешение legacy-asset → Manage.", "The key may not download this place${detail(response)}. Give the key the legacy-asset → Manage permission.")
                    }
                    404 -> L.t("Плейс не найден${detail(response)}.", "Place not found${detail(response)}.")
                    429 -> L.t("Слишком много запросов к Roblox. Подождите минуту.", "Too many requests to Roblox. Wait a minute.")
                    else -> failure(response)
                },
            )
        }
        val json = response.json()
        val location = json.optString("location").ifEmpty {
            json.optJSONArray("locations")?.optJSONObject(0)?.optString("location").orEmpty()
        }
        if (location.isEmpty()) {
            val reason = json.optJSONArray("errors")?.optJSONObject(0)?.optString("message").orEmpty()
            throw CloudError(L.t("Roblox не отдал файл плейса", "Roblox didn't return the place file") + if (reason.isEmpty()) "." else ": $reason.")
        }
        val file = request("GET", location, auth = false)
        if (file.code != 200) throw CloudError(L.t("Не удалось скачать файл плейса (${file.code}).", "Couldn't download the place file (${file.code})."))
        val bytes = file.body
        return if (bytes.size > 2 && bytes[0] == 0x1f.toByte() && bytes[1] == 0x8b.toByte()) {
            GZIPInputStream(ByteArrayInputStream(bytes)).use { it.readBytes() }
        } else {
            bytes
        }
    }

    /**
     * Uploads [bytes] as the place's new version: saved (Studio sees it,
     * players don't) or published (new servers run it). Returns the
     * version number.
     */
    fun upload(universe: String, place: String, bytes: ByteArray, xml: Boolean, publish: Boolean): Long {
        if (cookie) return uploadAsSession(place, bytes, xml)
        if (bytes.size > MAX_UPLOAD) {
            throw CloudError(L.t("Файл больше 10 МБ (${bytes.size / 1_048_576} МБ), а Roblox принимает места только до 10 МБ.", "The file is over 10 MB (${bytes.size / 1_048_576} MB), and Roblox only accepts places up to 10 MB."))
        }
        val type = if (publish) "Published" else "Saved"
        val response = request(
            "POST", "https://apis.roblox.com/universes/v1/$universe/places/$place/versions?versionType=$type",
            body = bytes, contentType = if (xml) "application/xml" else "application/octet-stream",
        )
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    400 -> L.t("Roblox не принял файл${detail(response)}.", "Roblox didn't accept the file${detail(response)}.")
                    401 -> L.t("Roblox не принял ключ${detail(response)}.", "Roblox didn't accept the key${detail(response)}.")
                    403 -> L.t("Ключу не разрешено сохранять в эту игру${detail(response)}. Проверьте разрешение universe-places → Write и выбранные игры.", "The key may not save to this game${detail(response)}. Check the universe-places → Write permission and the chosen games.")
                    404 -> L.t("Плейс не найден${detail(response)}.", "Place not found${detail(response)}.")
                    409 -> L.t("Roblox отказал${detail(response)}. Возможно, плейс не из этой игры или в нём включён Team Create.", "Roblox refused${detail(response)}. Maybe the place isn't from this game or Team Create is on.")
                    429 -> L.t("Слишком много сохранений подряд. Подождите минуту и повторите.", "Too many saves in a row. Wait a minute and try again.")
                    else -> failure(response)
                },
                response.code,
            )
        }
        return response.json().optLong("versionNumber", 0)
    }

    /**
     * Studio's own "publish to Roblox" for a signed-in session: the place
     * gets the file as its new published version. There is no "saved
     * only" here — that needs an API key.
     */
    private fun uploadAsSession(place: String, bytes: ByteArray, xml: Boolean): Long {
        if (bytes.size > MAX_SESSION_UPLOAD) {
            throw CloudError(L.t("Файл слишком большой для Roblox (${bytes.size / 1_048_576} МБ).", "The file is too big for Roblox (${bytes.size / 1_048_576} MB)."))
        }
        val response = request(
            "POST", "https://data.roblox.com/Data/Upload.ashx?assetid=$place",
            body = bytes, contentType = if (xml) "application/xml" else "application/octet-stream",
            userAgent = "Roblox/WinInet",
        )
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    401 -> L.t("Сеанс Roblox закончился — войдите снова.", "The Roblox session ended — sign in again.")
                    403 -> L.t("Roblox не разрешил сохранить в этот плейс${detail(response)}. Нужны права на редактирование игры.", "Roblox didn't allow saving to this place${detail(response)}. You need edit rights to the game.")
                    404 -> L.t("Плейс не найден${detail(response)}.", "Place not found${detail(response)}.")
                    409 -> L.t("Roblox отказал${detail(response)}. Возможно, в плейсе идёт Team Create.", "Roblox refused${detail(response)}. Maybe Team Create is running in the place.")
                    429 -> L.t("Слишком много сохранений подряд. Подождите минуту и повторите.", "Too many saves in a row. Wait a minute and try again.")
                    else -> failure(response)
                },
            )
        }
        // The body is the new version's asset version id, not its number.
        return 0
    }

    // ---- version notes ------------------------------------------------------

    /**
     * Gives version [version] of [place] a name and notes, as Studio's
     * "Save to Roblox with Notes" does (its Version History endpoint). A
     * [version] of 0 means "the newest one" — what a session upload made,
     * since that upload doesn't say which number it got. Returns the
     * version the notes went to.
     *
     * Roblox documents no Open Cloud way to do this: the endpoint is the one
     * Studio itself calls, with the signed-in session. An API key is tried
     * all the same and gets a clear message when Roblox refuses it.
     */
    fun saveNotes(place: String, version: Long, title: String, description: String): Long {
        val number = if (version > 0) version else latestVersion(place)
        val body = JSONObject()
            .put("title", title.take(MAX_TITLE))
            .put("description", description.take(MAX_DESCRIPTION))
            .toString()
            .toByteArray(Charsets.UTF_8)
        val response = request(
            "POST", "https://apis.roblox.com/place-version-history-api/v1/$place/version/$number/notes",
            body = body, contentType = "application/json",
        )
        if (response.code !in 200..299) throw CloudError(notesFailure(response))
        return number
    }

    /** The newest version of [place], from its version history. */
    private fun latestVersion(place: String): Long {
        val response = request("GET", "https://apis.roblox.com/place-version-history-api/v1/$place/history?pageSize=10")
        if (response.code != 200) throw CloudError(notesFailure(response))
        val versions = response.json().optJSONArray("placeVersions") ?: JSONArray()
        var newest = 0L
        for (index in 0 until versions.length()) {
            newest = maxOf(newest, versions.optJSONObject(index)?.optLong("version", 0) ?: 0)
        }
        if (newest <= 0) throw CloudError(L.t("Roblox не показал номер новой версии.", "Roblox didn't show the new version's number."))
        return newest
    }

    private fun notesFailure(response: Response): String = when (response.code) {
        401, 403 -> if (cookie) {
            L.t("Roblox не разрешил добавить заметки${detail(response)}.", "Roblox didn't allow adding notes${detail(response)}.")
        } else {
            L.t(
                "Заметки к версиям Roblox принимает только при входе через roblox.com, не по API-ключу${detail(response)}.",
                "Roblox only takes version notes with a roblox.com sign-in, not with an API key${detail(response)}.",
            )
        }
        400 -> L.t("Roblox не принял заметки${detail(response)}. Возможно, текст не прошёл модерацию.", "Roblox didn't accept the notes${detail(response)}. Maybe the text didn't pass moderation.")
        404 -> L.t("Roblox не нашёл эту версию${detail(response)}.", "Roblox didn't find this version${detail(response)}.")
        429 -> L.t("Слишком много запросов к Roblox. Подождите минуту.", "Too many requests to Roblox. Wait a minute.")
        else -> failure(response)
    }

    // ---- HTTP ---------------------------------------------------------------

    private class Response(val code: Int, val body: ByteArray, val csrf: String = "") {
        fun text(): String = String(body, Charsets.UTF_8)
        fun json(): JSONObject = runCatching { JSONObject(text()) }.getOrDefault(JSONObject())
    }

    private fun request(
        method: String,
        url: String,
        body: ByteArray? = null,
        contentType: String? = null,
        auth: Boolean = true,
        userAgent: String = "RobloxExplorer/1.0 (Android)",
    ): Response {
        val response = send(method, url, body, contentType, auth, userAgent)
        if (cookie && auth && response.code == 403 && response.csrf.isNotEmpty() && response.csrf != csrf) {
            // A cookie session must echo the token from its first refusal.
            csrf = response.csrf
            return send(method, url, body, contentType, auth, userAgent)
        }
        return response
    }

    private fun send(
        method: String,
        url: String,
        body: ByteArray?,
        contentType: String?,
        auth: Boolean,
        userAgent: String,
    ): Response {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.requestMethod = method
            connection.connectTimeout = 15_000
            connection.readTimeout = 120_000
            connection.instanceFollowRedirects = true
            connection.setRequestProperty("Accept", "application/json, */*")
            connection.setRequestProperty("User-Agent", userAgent)
            if (auth && cookie) {
                // Only to Roblox itself: a CDN link from `download` gets no cookie.
                val host = connection.url.host
                if (host == "roblox.com" || host.endsWith(".roblox.com")) {
                    connection.setRequestProperty("Cookie", ".ROBLOSECURITY=$secret")
                    if (csrf.isNotEmpty()) connection.setRequestProperty("X-CSRF-Token", csrf)
                }
            } else if (auth) {
                connection.setRequestProperty("x-api-key", secret)
            }
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", contentType ?: "application/octet-stream")
                connection.setFixedLengthStreamingMode(body.size)
                connection.outputStream.use { it.write(body) }
            }
            val code = connection.responseCode
            val stream: InputStream? = if (code in 200..299) connection.inputStream else connection.errorStream
            return Response(code, stream?.use { it.readBytes() } ?: ByteArray(0), connection.getHeaderField("x-csrf-token").orEmpty())
        } catch (err: IOException) {
            throw CloudError(L.t("Нет связи с Roblox: ${err.message ?: err.javaClass.simpleName}", "Can't reach Roblox: ${err.message ?: err.javaClass.simpleName}"))
        } finally {
            connection.disconnect()
        }
    }

    /** " (Roblox's own message)", if it gave one. */
    private fun detail(response: Response): String {
        val json = response.json()
        val message = json.optString("message").ifEmpty {
            json.optJSONArray("errors")?.optJSONObject(0)?.optString("message").orEmpty()
        }.ifEmpty {
            response.text().takeIf { it.length in 1..200 && !it.trimStart().startsWith("<") }.orEmpty()
        }.trim()
        return if (message.isEmpty()) "" else " ($message)"
    }

    private fun failure(response: Response): String = L.t("Ошибка Roblox ${response.code}${detail(response)}.", "Roblox error ${response.code}${detail(response)}.")

    private fun strings(array: JSONArray?): List<String> =
        if (array == null) emptyList() else (0 until array.length()).map { array.opt(it).toString() }

    companion object {
        /** The Place Publishing API's limit. */
        const val MAX_UPLOAD = 10 * 1024 * 1024

        /** Studio's publish takes larger places; Roblox's cap is 100 MB. */
        const val MAX_SESSION_UPLOAD = 100 * 1024 * 1024

        /** Studio's limits for a version's name and notes. */
        const val MAX_TITLE = 50

        /** How many groups an unrestricted key's game search looks into. */
        const val MAX_GROUPS = 15
        const val MAX_DESCRIPTION = 1000
    }
}
