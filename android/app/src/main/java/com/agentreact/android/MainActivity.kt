package com.agentreact.android

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.lifecycle.ViewModelProvider
import com.agentreact.android.ui.navigation.AppShell
import com.agentreact.android.ui.navigation.AppShellViewModel

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val viewModel = ViewModelProvider(this)[AppShellViewModel::class.java]
        setContent {
            AppShell(viewModel = viewModel)
        }
    }
}
