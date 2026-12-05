package com.chiwanpark.loom

import com.chiwanpark.loom.ui.matches
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LicensesTest {
    @Test
    fun everyCrateHasItsLicenseTexts() {
        val crates = Licenses.parseCrates(File("src/main/assets/licenses.json").readText())
        assertTrue(crates.size > 100)
        val names = crates.map { it.name }
        assertTrue("uniffi" in names)
        assertTrue("tokio" in names)
        assertFalse(names.any { it.startsWith("loom-") || it.startsWith("gpui") })
        crates.forEach { crate ->
            assertTrue(crate.name, crate.licenses.isNotEmpty())
            assertTrue(crate.name, crate.licenses.all { !it.text.isNullOrBlank() })
        }
    }

    @Test
    fun librariesTakeTheirLicensesFromTheList() {
        val libraries = Licenses.parseLibraries(
            """
            {"libraries":[
              {"uniqueId":"net.java.dev.jna:jna","artifactVersion":"5.19.1","name":"Java Native Access",
               "website":"https://github.com/java-native-access/jna","licenses":["LGPL-2.1-or-later","Apache-2.0"]},
              {"uniqueId":"com.google.mlkit:common","artifactVersion":"18.0.0","name":"",
               "scm":{"url":"https://example.com/mlkit"},"licenses":["9962f4"]}
            ],
            "licenses":{
              "Apache-2.0":{"name":"Apache License 2.0","url":"https://spdx.org/licenses/Apache-2.0.html","content":"Apache License\n","spdxId":"Apache-2.0"},
              "9962f4":{"name":"ML Kit Terms of Service","url":"https://developers.google.com/ml-kit/terms"}
            }}
            """,
        )
        assertEquals(listOf("com.google.mlkit:common", "Java Native Access"), libraries.map { it.name })
        val mlkit = libraries[0]
        assertEquals("library:com.google.mlkit:common", mlkit.key)
        assertEquals("https://example.com/mlkit", mlkit.url)
        assertEquals("ML Kit Terms of Service", mlkit.license)
        assertNull(mlkit.licenses.single().text)
        assertEquals("https://developers.google.com/ml-kit/terms", mlkit.licenses.single().url)
        val jna = libraries[1]
        assertEquals("LGPL-2.1-or-later, Apache-2.0", jna.license)
        assertEquals(listOf(null, "Apache License"), jna.licenses.map { it.text })
    }

    @Test
    fun spdxTemplatesShowTheirOriginalText() {
        val text = "Copyright (c) <<var;name=copyright;original= <year> <owner>;match=.+>>. All rights reserved.  \n" +
            "<<beginOptional>>Neither the name of <<var;name=organizationClause3;original=the copyright holder;match=.+>><<endOptional>>"
        assertEquals(
            "Copyright (c) <year> <owner>. All rights reserved.\nNeither the name of the copyright holder",
            Licenses.fillTemplate(text),
        )
    }

    @Test
    fun searchMatchesEveryWord() {
        val crate = Component("crate:serde@1.0.0", "serde", "1.0.0", "MIT OR Apache-2.0", null, emptyList())
        assertTrue(crate.matches(""))
        assertTrue(crate.matches("SERDE mit"))
        assertTrue(crate.matches("crate:"))
        assertFalse(crate.matches("serde zlib"))
    }
}
