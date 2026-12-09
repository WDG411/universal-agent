package com.agentreact.android

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.ui.navigation.AppShell

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val prefsStore = PreferencesStore(applicationContext)
        setContent {
            AppShell(prefsStore = prefsStore)
        }
    }
}
