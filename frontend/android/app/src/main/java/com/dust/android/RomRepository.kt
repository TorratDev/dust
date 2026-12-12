package com.dust.android

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class RomEntry(
    val uriString: String,
    val title: String,
    val addedAtMs: Long,
)

data class AppSettings(
    val useJit: Boolean = true,
    val directBoot: Boolean = true,
    val muteInTurbo: Boolean = false,
    val showFps: Boolean = true,
    val defaultTurboCode: Int = 0,
)

class RomRepository(private val context: Context) {
    private val prefs = context.getSharedPreferences("dust_prefs", Context.MODE_PRIVATE)

    fun loadRoms(): List<RomEntry> {
        val raw = prefs.getString("roms", "[]") ?: "[]"
        val arr = JSONArray(raw)
        val result = ArrayList<RomEntry>(arr.length())
        for (i in 0 until arr.length()) {
            val obj = arr.getJSONObject(i)
            result.add(
                RomEntry(
                    uriString = obj.getString("uri"),
                    title = obj.getString("title"),
                    addedAtMs = obj.optLong("addedAt", 0L),
                )
            )
        }
        return result.sortedByDescending { it.addedAtMs }
    }

    fun addRomUri(uri: Uri): RomEntry {
        try {
            context.contentResolver.takePersistableUriPermission(
                uri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION
            )
        } catch (_: SecurityException) {
        }
        val doc = DocumentFile.fromSingleUri(context, uri)
        val title = doc?.name?.removeSuffix(".nds") ?: uri.lastPathSegment ?: "Nintendo DS ROM"
        val entry = RomEntry(uri.toString(), title, System.currentTimeMillis())
        val updated = loadRoms().filterNot { it.uriString == entry.uriString }.toMutableList()
        updated.add(0, entry)
        saveRoms(updated)
        return entry
    }

    fun removeRom(uriString: String) {
        saveRoms(loadRoms().filterNot { it.uriString == uriString })
    }

    private fun saveRoms(list: List<RomEntry>) {
        val arr = JSONArray()
        for (item in list) {
            arr.put(
                JSONObject().apply {
                    put("uri", item.uriString)
                    put("title", item.title)
                    put("addedAt", item.addedAtMs)
                }
            )
        }
        prefs.edit().putString("roms", arr.toString()).apply()
    }

    fun loadSettings(): AppSettings {
        return AppSettings(
            useJit = prefs.getBoolean("use_jit", true),
            directBoot = prefs.getBoolean("direct_boot", true),
            muteInTurbo = prefs.getBoolean("mute_in_turbo", false),
            showFps = prefs.getBoolean("show_fps", true),
            defaultTurboCode = prefs.getInt("default_turbo", 0),
        )
    }

    fun saveSettings(settings: AppSettings) {
        prefs.edit()
            .putBoolean("use_jit", settings.useJit)
            .putBoolean("direct_boot", settings.directBoot)
            .putBoolean("mute_in_turbo", settings.muteInTurbo)
            .putBoolean("show_fps", settings.showFps)
            .putInt("default_turbo", settings.defaultTurboCode)
            .apply()
    }

    fun saveFileFor(uriString: String): File {
        val dir = File(context.filesDir, "saves").apply { mkdirs() }
        val key = uriString.hashCode().toUInt().toString(16)
        return File(dir, "$key.sav")
    }

    fun stateFileFor(uriString: String, slot: Int = 0): File {
        val dir = File(context.filesDir, "states").apply { mkdirs() }
        val key = uriString.hashCode().toUInt().toString(16)
        return File(dir, "${key}_slot$slot.dsv")
    }

    fun buildConfigJson(settings: AppSettings): String {
        val biosDir = File(context.filesDir, "bios")
        val bios7 = File(biosDir, "bios7.bin").takeIf { it.exists() }?.absolutePath
        val bios9 = File(biosDir, "bios9.bin").takeIf { it.exists() }?.absolutePath
        val fw = File(biosDir, "firmware.bin").takeIf { it.exists() }?.absolutePath
        return JSONObject().apply {
            put("use_jit", settings.useJit)
            put("direct_boot", settings.directBoot)
            put("mute_in_turbo", settings.muteInTurbo)
            if (bios7 != null) put("bios7_path", bios7)
            if (bios9 != null) put("bios9_path", bios9)
            if (fw != null) put("firmware_path", fw)
        }.toString()
    }

    fun importBiosFile(uri: Uri, targetName: String): Boolean {
        val dir = File(context.filesDir, "bios").apply { mkdirs() }
        val target = File(dir, targetName)
        return try {
            context.contentResolver.openInputStream(uri)?.use { input ->
                target.outputStream().use { output -> input.copyTo(output) }
            }
            target.exists()
        } catch (_: Exception) {
            false
        }
    }
}
