package com.chiwanpark.loom.ui

import android.content.res.Configuration
import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview
import com.android.tools.screenshot.PreviewTest
import com.chiwanpark.loom.Component
import com.chiwanpark.loom.LicenseText
import com.chiwanpark.loom.Licenses

private const val MIT = "MIT License\n\nCopyright (c) 2014 The Rust Project Developers\n\n" +
    "Permission is hereby granted, free of charge, to any person obtaining a copy of this software and " +
    "associated documentation files (the \"Software\"), to deal in the Software without restriction."

private val sampleLicenses = Licenses(
    license = "GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007",
    notice = "Loom\nCopyright (C) Chiwan Park",
    fonts = listOf(
        Component("font:jetbrains-mono", "JetBrains Mono", "2.304", "OFL-1.1", null, listOf(LicenseText("OFL-1.1", "SIL OPEN FONT LICENSE"))),
    ),
    libraries = listOf(
        Component("library:androidx.activity:activity", "Activity", "1.13.0", "Apache-2.0", null, emptyList()),
        Component("library:net.java.dev.jna:jna", "Java Native Access", "5.19.1", "LGPL-2.1-or-later, Apache-2.0", null, emptyList()),
    ),
    crates = listOf(
        Component("crate:serde@1.0.229", "serde", "1.0.229", "MIT OR Apache-2.0", null, emptyList()),
        Component("crate:tokio@1.54.1", "tokio", "1.54.1", "MIT", null, emptyList()),
    ),
)

private val sampleCrate = Component(
    "crate:serde@1.0.229",
    "serde",
    "1.0.229",
    "MIT OR Apache-2.0",
    "https://github.com/serde-rs/serde",
    listOf(LicenseText("MIT", MIT)),
)

@PreviewTest
@Preview(name = "About, light", widthDp = 392, heightDp = 860, showBackground = true)
@Composable
fun AboutLight() = PreviewTheme(dark = false) { AboutContent("0.12.0", sampleLicenses, "", {}) {} }

@PreviewTest
@Preview(
    name = "About, dark",
    widthDp = 392,
    heightDp = 860,
    showBackground = true,
    uiMode = Configuration.UI_MODE_NIGHT_YES,
)
@Composable
fun AboutDark() = PreviewTheme(dark = true) { AboutContent("0.12.0", sampleLicenses, "", {}) {} }

@PreviewTest
@Preview(name = "License texts", widthDp = 392, heightDp = 420, showBackground = true)
@Composable
fun LicenseTextsLight() = PreviewTheme(dark = false) { LicenseTexts(sampleCrate) }
