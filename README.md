# ClickTool

一个基于 Rust + egui 的 Windows 连点器工具，参考 [MouseClickTool](https://github.com/lalakii/MouseClickTool) 实现。

## 功能

- **键盘连点**（核心亮点）：支持字母、数字、F1~F12、方向键、Space、Enter 等 **40+ 按键**
  - 两种子模式：**按键连点**（点击后自动松开）/ **按键长按**（按住不松）
  - **按键捕获**：点击"选择"按钮后按下目标键，即可快速设置键位
- **鼠标连点**：左键、右键、滚轮上/下
- **鼠标长按**：左键长按、右键长按
- **间隔调节**：1 ~ 5000 ms，自由控制点击频率
- **随机扰动**：开启后间隔在 ±20% 范围内浮动，模拟更自然的点击
- **次数限制**：可设定自动停止次数（0 = 无限）
- **全局热键**：F1 一键开始/停止，无需切回窗口，后台游戏/办公场景友好
- **配置持久化**：自动保存至 `%APPDATA%\ClickTool\config.ini`
- **无边框窗口**：支持拖拽移动，始终置顶，不遮挡内容

## 截图

![ClickTool](screenshot.png)

## 使用说明

### 键盘连点（推荐用法）

1. 将模式切换为 **"按键连点"** 或 **"按键长按"**
2. 点击键位旁的 **"选择"** 按钮，然后按下目标按键（如 `A`、`Space`、`F1` 等）
3. 设置间隔（毫秒），建议 50~200 ms
4. 按 **F1** 或点击"开始"按钮启动，工具会在后台持续模拟按键
5. 再次按 **F1** 或点击"停止"结束

### 鼠标连点

1. 选择模式（左键 / 右键 / 滚轮 / 长按等）
2. 设置间隔（毫秒）
3. 如需限定次数，在"次数"中输入数字（0 为无限）
4. 按 **F1** 或点击"开始"按钮启动
5. 再次按 **F1** 或点击"停止"按钮结束

## 构建

```bash
# 开发构建
cargo build

# 发布构建（推荐，产物约 3 MB）
cargo build --release
```

## 依赖

- [eframe](https://github.com/emilk/egui) / [egui](https://github.com/emilk/egui) — 跨平台 GUI
- [windows](https://github.com/microsoft/windows-rs) — Win32 API 绑定
- [rand](https://github.com/rust-random/rand) — 随机扰动
- [directories](https://github.com/dirs-dev/directories-rs) — 配置目录定位

## 致谢

- 界面与功能参考 [lalakii/MouseClickTool](https://github.com/lalakii/MouseClickTool)

## License

MIT
