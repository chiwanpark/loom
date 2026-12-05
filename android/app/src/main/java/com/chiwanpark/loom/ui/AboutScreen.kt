package com.chiwanpark.loom.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.chiwanpark.loom.Component
import com.chiwanpark.loom.LicenseText
import com.chiwanpark.loom.Licenses
import com.chiwanpark.loom.LoomApplication
import com.chiwanpark.loom.R
import com.chiwanpark.loom.Screen
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

const val LOOM_REPOSITORY = "https://github.com/chiwanpark/loom"
const val LOOM_COPYRIGHT = "Copyright (C) Chiwan Park"
const val LOOM_LEGAL =
    "Loom is free software: you can redistribute it and/or modify it under the terms of the GNU General " +
        "Public License, version 3 or (at your option) any later version. Loom comes with ABSOLUTELY NO WARRANTY."

private const val LICENSE_KEY = "loom:license"
private const val NOTICE_KEY = "loom:notice"

@Composable
private fun rememberLicenses(): Licenses? {
    val context = LocalContext.current
    val licenses by produceState<Licenses?>(null) {
        value = withContext(Dispatchers.IO) { Licenses.get(context) }
    }
    return licenses
}

fun Component.matches(query: String): Boolean {
    val haystack = "$name $version $license $key".lowercase()
    return query.split(' ').filter { it.isNotBlank() }.all { haystack.contains(it.lowercase()) }
}

@Composable
fun AboutScreen(app: LoomApplication) {
    val context = LocalContext.current
    val version = remember {
        runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull()
    }
    val licenses = rememberLicenses()
    var query by rememberSaveable { mutableStateOf("") }
    Scaffold(topBar = { LoomTopBar("About", onBack = { app.navigator.pop() }) }) { padding ->
        AboutContent(version, licenses, query, { query = it }, Modifier.padding(padding)) { key ->
            app.navigator.push(Screen.License(key))
        }
    }
}

@Composable
fun AboutContent(
    version: String?,
    licenses: Licenses?,
    query: String,
    onQuery: (String) -> Unit,
    modifier: Modifier = Modifier,
    onOpen: (String) -> Unit,
) {
    LazyColumn(modifier.fillMaxSize()) {
        item(key = "header") { AboutHeader(version) }
        item(key = "loom") { SectionLabel("Loom") }
        item(key = LICENSE_KEY) {
            ComponentRow("License", "GPL-3.0-or-later") { onOpen(LICENSE_KEY) }
        }
        item(key = NOTICE_KEY) {
            ComponentRow("Notice", "Parts of Loom that come from other projects") { onOpen(NOTICE_KEY) }
        }
        item(key = "search") {
            CompactTextField(
                query,
                onQuery,
                Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge, vertical = 8.dp),
                placeholder = "Search libraries and crates",
                maxLines = 1,
            )
        }
        if (licenses == null) {
            item(key = "loading") { SectionLabel("Reading the licenses…") }
        } else {
            components("Fonts", licenses.fonts.filter { it.matches(query) }, onOpen)
            components("Android libraries", licenses.libraries.filter { it.matches(query) }, onOpen)
            components("Rust crates", licenses.crates.filter { it.matches(query) }, onOpen)
        }
    }
}

private fun LazyListScope.components(title: String, components: List<Component>, onOpen: (String) -> Unit) {
    item(key = "section:$title") { SectionLabel("$title (${components.size})") }
    items(components, key = { it.key }) { component ->
        ComponentRow("${component.name} ${component.version}".trim(), component.license) {
            onOpen(component.key)
        }
    }
}

@Composable
private fun AboutHeader(version: String?) {
    val uri = LocalUriHandler.current
    Column(
        Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Image(painterResource(R.drawable.logo), "Loom logo", Modifier.size(48.dp))
            Column {
                Text("Loom", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
                if (version != null) {
                    Text(version, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
        Text(LOOM_COPYRIGHT, style = MaterialTheme.typography.bodyMedium)
        Text(LOOM_LEGAL, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        TextButton(onClick = { uri.openUri(LOOM_REPOSITORY) }) {
            LoomIcon(LoomIcons.ExternalLink, null, size = 16.dp)
            Text("Source code", Modifier.padding(start = 6.dp))
        }
    }
    HorizontalDivider()
}

@Composable
private fun SectionLabel(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.fillMaxWidth().padding(start = LoomSpacing.edge, end = LoomSpacing.edge, top = 16.dp, bottom = 4.dp),
    )
}

@Composable
private fun ComponentRow(title: String, license: String, onClick: () -> Unit) {
    CompactListItem(
        headlineContent = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = { Text(license, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        trailingContent = {
            LoomIcon(LoomIcons.ChevronRight, null, size = 18.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        },
        modifier = Modifier.clickable(onClick = onClick),
    )
}

@Composable
fun LicenseScreen(app: LoomApplication, key: String) {
    val licenses = rememberLicenses()
    val component = licenses?.let {
        when (key) {
            LICENSE_KEY -> Component(key, "Loom", "", "GPL-3.0-or-later", LOOM_REPOSITORY, listOf(LicenseText("", it.license)))
            NOTICE_KEY -> Component(key, "Notice", "", "", null, listOf(LicenseText("", it.notice)))
            else -> it.find(key)
        }
    }
    val title = component?.let { "${it.name} ${it.version}".trim() } ?: "License"
    Scaffold(
        topBar = {
            LoomTopBar(title, subtitle = component?.license?.ifEmpty { null }, onBack = { app.navigator.pop() })
        },
    ) { padding ->
        when {
            licenses == null -> CenteredMessage("Reading the licenses…")
            component == null -> CenteredMessage("This app has no license of $key.", error = true)
            else -> LicenseTexts(component, Modifier.padding(padding))
        }
    }
}

@Composable
fun LicenseTexts(component: Component, modifier: Modifier = Modifier) {
    val uri = LocalUriHandler.current
    Column(
        modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        component.url?.let { url ->
            TextButton(onClick = { uri.openUri(url) }, Modifier.padding(horizontal = 4.dp)) {
                LoomIcon(LoomIcons.ExternalLink, null, size = 16.dp)
                Text(url, Modifier.padding(start = 6.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        component.licenses.forEach { license ->
            Column(
                Modifier.fillMaxWidth().padding(horizontal = LoomSpacing.edge),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (license.id.isNotEmpty()) {
                    Text(license.id, style = MaterialTheme.typography.titleSmall)
                }
                val text = license.text
                if (text != null) {
                    SelectionContainer { Text(text, style = codeStyle()) }
                } else {
                    val url = license.url
                    Text(
                        if (url != null) "The text of this license is at $url." else "The library names no license text.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = if (url != null) Modifier.clickable { uri.openUri(url) } else Modifier,
                    )
                }
            }
        }
    }
}
