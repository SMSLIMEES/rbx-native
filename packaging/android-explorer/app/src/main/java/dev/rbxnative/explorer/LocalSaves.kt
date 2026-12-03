package dev.rbxnative.explorer

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException

/**
 * Local copies of Roblox places: what a save that couldn't reach Roblox
 * (no internet, a refused upload) or "save locally" leaves in the app's own
 * files, kept until the place is saved to Roblox. Each copy is two files
 * named after the place: `<place>.place` (the bytes, binary or XML as the
 * page sent them) and `<place>.json` (its universe, file name, size and
 * time). The page's side is `crates/rbx_explorer/src/local.rs`; the Windows
 * app keeps the same files (`packaging/windows-explorer/src/local.rs`).
 */
class LocalSaves(private val dir: File) {
    private fun valid(id: String): Boolean = id.isNotEmpty() && id.length <= 24 && id.all { it in '0'..'9' }

    private fun data(place: String) = File(dir, "$place.place")

    private fun meta(place: String) = File(dir, "$place.json")

    /** Every copy whose bytes are there, newest first. */
    @Synchronized
    fun list(): JSONArray {
        val items = dir.listFiles { file -> file.name.endsWith(".json") }.orEmpty().mapNotNull { file ->
            val place = file.name.removeSuffix(".json")
            if (!valid(place) || !data(place).isFile) return@mapNotNull null
            runCatching { JSONObject(file.readText()).put("place", place) }.getOrNull()
        }.sortedByDescending { it.optLong("time") }
        return JSONArray().apply { items.forEach { put(it) } }
    }

    /** Keeps [bytes] as [place]'s copy (replacing an older one). */
    @Synchronized
    fun save(universe: String, place: String, name: String, bytes: ByteArray) {
        if (!valid(place) || !(universe.isEmpty() || valid(universe))) throw IOException("not a place ID")
        if (bytes.isEmpty()) throw IOException("nothing to save")
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("can't make $dir")
        writeAtomic(data(place), bytes)
        val info = JSONObject()
            .put("universe", universe)
            .put("place", place)
            .put("name", name)
            .put("size", bytes.size)
            .put("time", System.currentTimeMillis())
        writeAtomic(meta(place), info.toString().toByteArray())
    }

    /** [place]'s copy: its details and bytes. */
    @Synchronized
    fun read(place: String): Pair<JSONObject, ByteArray> {
        if (!valid(place)) throw IOException("not a place ID")
        val bytes = data(place).readBytes()
        val info = runCatching { JSONObject(meta(place).readText()) }.getOrDefault(JSONObject())
        return info to bytes
    }

    /** Lets [place]'s copy go (it reached Roblox, or the user said so). */
    @Synchronized
    fun discard(place: String) {
        if (!valid(place)) return
        data(place).delete()
        meta(place).delete()
    }

    /** Beside the target first, then over it: a crash mid-write leaves the old copy. */
    private fun writeAtomic(target: File, bytes: ByteArray) {
        val temp = File(target.parentFile, target.name + ".tmp")
        temp.writeBytes(bytes)
        if (!temp.renameTo(target)) {
            target.delete()
            if (!temp.renameTo(target)) {
                temp.delete()
                throw IOException("can't write $target")
            }
        }
    }
}
