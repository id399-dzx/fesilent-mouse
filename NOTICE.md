# 来源与权利说明

Fesilent Mouse 是 [Yujay-Z/MouseShare](https://github.com/Yujay-Z/MouseShare) 的 GitHub Fork。

- 上游作者：Yujay-Z 及原项目贡献者。原项目的提交历史和作者信息完整保留。
- 本 Fork 维护账号：[id399-dzx](https://github.com/id399-dzx)。
- 本次修改：产品名称、原生设置界面、连接地址校验与提示、独立应用目录和构建流程。
- 网络协议、键鼠控制、剪贴板与文件传输等核心能力来自上游；原图标资产继续沿用上游版本。

上游公开仓库未附加开源许可证，并在 README 中声明其他权利保留。本 Fork 没有为上游代码或图标追加许可证，也不声称取得这些内容的著作权或商用授权。若需要再发布、商用或采用特定开源许可，请向相应权利人取得授权。

本文件用于保留来源和说明修改范围，不是新的开源许可证。

## 第三方代码

`crates/app/src/ui/liquid_glass.rs` 的液态玻璃光学着色器与阻尼弹簧系统移植自 [bilalgursen/liquid-glass](https://github.com/bilalgursen/liquid-glass)，该项目以 MIT 许可证发布。按其许可要求，原版权与许可声明全文保留如下：

```text
MIT License

Copyright (c) 2026 Bilal Abdullah Gürşen

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### PaneDuo

Windows 外设电量读取（设备树电量属性、低功耗蓝牙电池服务、罗技 HID++）移植自 [NEXT-GA/PaneDuo](https://github.com/NEXT-GA/PaneDuo)，该项目以 MIT 许可证发布。涉及文件：`crates/platform/src/battery.rs`、`crates/platform-windows/src/battery.rs`、`crates/platform-windows/src/hidpp.rs`。按其许可要求，原版权与许可声明全文保留如下：

```text
MIT License

Copyright (c) 2026 lzhhenr

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### Snug

Mac 端的手机屏组件（`helpers/phone-screen`，打包后是 `Contents/Helpers/PhoneScreen.app`）源自 [zephyr4123/snug](https://github.com/zephyr4123/snug) v2.16.5，该项目以 MIT 许可证发布。上游文件原样放在 `helpers/phone-screen/upstream/`，我们的改动都在 `helpers/phone-screen/snug.patch`。其中虚拟屏接口的声明文件 `CGVirtualDisplay.h` 由 Snug 取自 [huberdf/FreeDisplay](https://github.com/huberdf/FreeDisplay)，其说明写明以 MIT 许可证发布。按其许可要求，原版权与许可声明全文保留如下，并随 App 放在组件的 `Contents/Resources/LICENSES.txt`：

```text
MIT License

Copyright (c) 2026 AoyamaShou
Copyright (c) 2026 zephyr4123

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### Virtual Display Driver

Windows 端手机屏用的虚拟显示驱动是 [VirtualDrivers/Virtual-Display-Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver) 26.12.3 的官方发布文件，未作改动，编在 Windows 程序里，用户第一次打开手机屏时才安装。该项目以 MIT 许可证发布，原版权与许可声明如下，安装时也放进驱动所在的文件夹：

```text
MIT License

Copyright (c) 2024 Virtual Display

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## 演示视频的音频

`docs/media/fesilent-mouse-promo.mp4` 中的背景音乐为 Mixkit 的 House Vibez（Lily J），按 [Mixkit Stock Music Free License](https://mixkit.co/license/#musicFree) 使用，不要求署名；音效 12 段均来自 [Freesound](https://freesound.org)，许可为 CC0。视频画面中的设备名称与 IP 地址为演示数据。
