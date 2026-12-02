import './assets/main.css'

import { installBridge } from './bridge'

// 先安装 Tauri 桥接，再动态加载页面；ES 静态导入会先于函数执行，
// 因此不能用静态 import App.vue。
installBridge()
void import('./bootstrap')
