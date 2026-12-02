import { createApp } from 'vue'
import App from './App.vue'
import { applyTheme } from './composables/useSettings'

// 桥接安装完成后再加载页面组件，避免 composable 顶层访问 window.api
applyTheme(window.api.settings.initialTheme)
createApp(App).mount('#app')
