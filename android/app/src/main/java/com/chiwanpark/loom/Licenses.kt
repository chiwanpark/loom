package com.chiwanpark.loom

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

data class LicenseText(val id: String, val text: String?, val url: String? = null)

data class Component(
    val key: String,
    val name: String,
    val version: String,
    val license: String,
    val url: String?,
    val licenses: List<LicenseText>,
)

class Licenses(
    val license: String,
    val notice: String,
    val fonts: List<Component>,
    val libraries: List<Component>,
    val crates: List<Component>,
) {
    fun find(key: String): Component? =
        fonts.find { it.key == key } ?: libraries.find { it.key == key } ?: crates.find { it.key == key }

    companion object {
        @Volatile private var loaded: Licenses? = null

        fun get(context: Context): Licenses = loaded ?: synchronized(this) {
            loaded ?: load(context.applicationContext).also { loaded = it }
        }

        private fun load(context: Context): Licenses {
            fun asset(name: String) = context.assets.open(name).bufferedReader().use { it.readText() }
            val libraries = context.resources.openRawResource(R.raw.aboutlibraries).bufferedReader().use { it.readText() }
            return Licenses(
                license = asset("LICENSE"),
                notice = asset("NOTICE"),
                fonts = listOf(
                    Component(
                        key = "font:jetbrains-mono",
                        name = "JetBrains Mono",
                        version = "2.304",
                        license = "OFL-1.1",
                        url = "https://github.com/JetBrains/JetBrainsMono",
                        licenses = listOf(LicenseText("OFL-1.1", asset("JetBrainsMono-OFL.txt"))),
                    ),
                ),
                libraries = parseLibraries(libraries),
                crates = parseCrates(asset("licenses.json")),
            )
        }

        fun parseCrates(json: String): List<Component> {
            val root = JSONObject(json)
            val texts = root.getJSONObject("texts")
            return root.getJSONArray("packages").objects().map { crate ->
                val name = crate.getString("name")
                val version = crate.getString("version")
                Component(
                    key = "crate:$name@$version",
                    name = name,
                    version = version,
                    license = crate.getString("license"),
                    url = crate.optString("url").ifEmpty { null },
                    licenses = crate.getJSONArray("licenses").objects().map {
                        LicenseText(it.getString("id"), texts.optString(it.getString("text")).ifEmpty { null })
                    },
                )
            }
        }

        fun parseLibraries(json: String): List<Component> {
            val root = JSONObject(json)
            val licenses = root.optJSONObject("licenses") ?: JSONObject()
            return root.getJSONArray("libraries").objects().map { library ->
                val id = library.getString("uniqueId")
                val ids = library.optJSONArray("licenses")?.strings().orEmpty()
                val texts = ids.map { key ->
                    val license = licenses.optJSONObject(key)
                    LicenseText(
                        id = license?.optString("spdxId")?.ifEmpty { null } ?: license?.optString("name")?.ifEmpty { null } ?: key,
                        text = license?.optString("content")?.let(::fillTemplate)?.ifBlank { null },
                        url = license?.optString("url")?.ifEmpty { null },
                    )
                }
                Component(
                    key = "library:$id",
                    name = library.optString("name").ifEmpty { id },
                    version = library.optString("artifactVersion"),
                    license = texts.joinToString(", ") { it.id }.ifEmpty { "Unknown" },
                    url = library.optString("website").ifEmpty { null }
                        ?: library.optJSONObject("scm")?.optString("url")?.ifEmpty { null },
                    licenses = texts,
                )
            }.sortedBy { it.name.lowercase() }
        }

        private val templateVariable = Regex("""<<var;.*?original=(.*?);match=.*?>>""", RegexOption.DOT_MATCHES_ALL)
        private val templateMarker = Regex("""<<(beginOptional|endOptional)[^>]*>>""")

        fun fillTemplate(text: String): String =
            text.replace(templateVariable) { it.groupValues[1].trim() }.replace(templateMarker, "")
                .lines().joinToString("\n") { it.trimEnd() }.trim()

        private fun JSONArray.objects(): List<JSONObject> = (0 until length()).map { getJSONObject(it) }

        private fun JSONArray.strings(): List<String> = (0 until length()).map { getString(it) }
    }
}
