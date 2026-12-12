package com.dust.android

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import com.dust.android.ui.LibraryScreen

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val repo = RomRepository(this)

        setContent {
            MaterialTheme(colorScheme = darkColorScheme()) {
                var roms by remember { mutableStateOf(repo.loadRoms()) }
                var settings by remember { mutableStateOf(repo.loadSettings()) }
                var pendingBiosTarget by remember { mutableStateOf<String?>(null) }

                val romPicker = rememberLauncherForActivityResult(
                    ActivityResultContracts.OpenDocument()
                ) { uri ->
                    if (uri != null) {
                        val added = repo.addRomUri(uri)
                        roms = repo.loadRoms()
                        launchRom(added)
                    }
                }

                val biosPicker = rememberLauncherForActivityResult(
                    ActivityResultContracts.OpenDocument()
                ) { uri ->
                    val target = pendingBiosTarget
                    if (uri != null && target != null) {
                        repo.importBiosFile(uri, target)
                    }
                    pendingBiosTarget = null
                }

                LibraryScreen(
                    roms = roms,
                    settings = settings,
                    onAddRom = { romPicker.launch(arrayOf("*/*")) },
                    onOpenRom = { entry -> launchRom(entry) },
                    onRemoveRom = { entry ->
                        repo.removeRom(entry.uriString)
                        roms = repo.loadRoms()
                    },
                    onUpdateSettings = { updated ->
                        settings = updated
                        repo.saveSettings(updated)
                    },
                    onImportBios = { filename ->
                        pendingBiosTarget = filename
                        biosPicker.launch(arrayOf("*/*"))
                    },
                )
            }
        }
    }

    private fun launchRom(entry: RomEntry) {
        val intent = Intent(this, EmulatorActivity::class.java).apply {
            putExtra(EmulatorActivity.EXTRA_ROM_URI, entry.uriString)
            putExtra(EmulatorActivity.EXTRA_ROM_TITLE, entry.title)
        }
        startActivity(intent)
    }
}
