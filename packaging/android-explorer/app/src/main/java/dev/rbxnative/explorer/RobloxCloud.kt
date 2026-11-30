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

/** A failure worth showing the user as is (already in Russian). */
class CloudError(message: String) : Exception(message)

/**
 * Roblox's web APIs, as far as the app needs them. Blocking: call off the
 * main thread.
 *
 * Authenticated calls use an Open Cloud API key (`x-api-key`); the only
 * way Roblox lets a third-party app publish a place is the Place
 * Publishing API, and it takes API keys only. The names of games and
 * places come from Roblox's public endpoints, which need no key at all.
 */
class RobloxCloud(private val apiKey: String) {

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

    fun introspect(): KeyInfo {
        val response = request(
            "POST", "https://apis.roblox.com/api-keys/v1/introspect",
            body = JSONObject().put("apiKey", apiKey).toString().toByteArray(),
            contentType = "application/json", auth = false,
        )
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    400, 401, 404 -> "Roblox не принял ключ. Проверьте, что он скопирован целиком."
                    403 -> "Roblox не пускает с этим ключом${detail(response)}. Если у ключа ограничены IP-адреса, снимите ограничение."
                    else -> failure(response)
                },
            )
        }
        val json = response.json()
        if (!json.optBoolean("enabled", true)) throw CloudError("Ключ выключен в Creator Dashboard. Включите его (Enable Key) и попробуйте снова.")
        if (json.optBoolean("expired", false)) throw CloudError("Срок действия ключа истёк. Продлите его в Creator Dashboard или создайте новый.")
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
            val response = runCatching { request("GET", url, auth = false) }.getOrNull()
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
        if (id.isNullOrEmpty() || id == "null") throw CloudError("Плейс $placeId не найден.")
        return id
    }

    /**
     * The place's current saved version, as a place file.
     * Asset Delivery answers with a short-lived CDN link; the file there may
     * be gzipped.
     */
    fun download(placeId: String): ByteArray {
        val response = request("GET", "https://apis.roblox.com/asset-delivery-api/v1/assetId/$placeId")
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    401 -> "Roblox не принял ключ${detail(response)}."
                    403 -> "Ключу не разрешено скачивать этот плейс${detail(response)}. Добавьте ключу разрешение legacy-asset → Manage."
                    404 -> "Плейс не найден${detail(response)}."
                    429 -> "Слишком много запросов к Roblox. Подождите минуту."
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
            throw CloudError("Roblox не отдал файл плейса" + if (reason.isEmpty()) "." else ": $reason.")
        }
        val file = request("GET", location, auth = false)
        if (file.code != 200) throw CloudError("Не удалось скачать файл плейса (${file.code}).")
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
        if (bytes.size > MAX_UPLOAD) {
            throw CloudError("Файл больше 10 МБ (${bytes.size / 1_048_576} МБ), а Roblox принимает места только до 10 МБ.")
        }
        val type = if (publish) "Published" else "Saved"
        val response = request(
            "POST", "https://apis.roblox.com/universes/v1/$universe/places/$place/versions?versionType=$type",
            body = bytes, contentType = if (xml) "application/xml" else "application/octet-stream",
        )
        if (response.code != 200) {
            throw CloudError(
                when (response.code) {
                    400 -> "Roblox не принял файл${detail(response)}."
                    401 -> "Roblox не принял ключ${detail(response)}."
                    403 -> "Ключу не разрешено сохранять в эту игру${detail(response)}. Проверьте разрешение universe-places → Write и выбранные игры."
                    404 -> "Плейс не найден${detail(response)}."
                    409 -> "Roblox отказал${detail(response)}. Возможно, плейс не из этой игры или в нём включён Team Create."
                    429 -> "Слишком много сохранений подряд. Подождите минуту и повторите."
                    else -> failure(response)
                },
            )
        }
        return response.json().optLong("versionNumber", 0)
    }

    // ---- HTTP ---------------------------------------------------------------

    private class Response(val code: Int, val body: ByteArray) {
        fun text(): String = String(body, Charsets.UTF_8)
        fun json(): JSONObject = runCatching { JSONObject(text()) }.getOrDefault(JSONObject())
    }

    private fun request(
        method: String,
        url: String,
        body: ByteArray? = null,
        contentType: String? = null,
        auth: Boolean = true,
    ): Response {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.requestMethod = method
            connection.connectTimeout = 15_000
            connection.readTimeout = 120_000
            connection.instanceFollowRedirects = true
            connection.setRequestProperty("Accept", "application/json, */*")
            connection.setRequestProperty("User-Agent", "RBX-Explorer/1.0 (Android)")
            if (auth) connection.setRequestProperty("x-api-key", apiKey)
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", contentType ?: "application/octet-stream")
                connection.setFixedLengthStreamingMode(body.size)
                connection.outputStream.use { it.write(body) }
            }
            val code = connection.responseCode
            val stream: InputStream? = if (code in 200..299) connection.inputStream else connection.errorStream
            return Response(code, stream?.use { it.readBytes() } ?: ByteArray(0))
        } catch (err: IOException) {
            throw CloudError("Нет связи с Roblox: ${err.message ?: err.javaClass.simpleName}")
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

    private fun failure(response: Response): String = "Ошибка Roblox ${response.code}${detail(response)}."

    private fun strings(array: JSONArray?): List<String> =
        if (array == null) emptyList() else (0 until array.length()).map { array.opt(it).toString() }

    companion object {
        /** The Place Publishing API's limit. */
        const val MAX_UPLOAD = 10 * 1024 * 1024
    }
}
