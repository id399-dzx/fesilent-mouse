# 官网

Fesilent Mouse 的官方网页：一个静态页面，没有框架，也不用构建。网址是 <https://mouse.fesilent.com>：网页托管在 Vercel 的 `fesilent-mouse` 项目，域名解析在腾讯云 DNSPod（主机记录 `mouse`，CNAME）。已经能打开，但还没有正式公开，暂时不让搜索引擎收录。

## 本机预览

```bash
python3 -m http.server 4173 --directory site
```

然后打开 <http://localhost:4173>。

## 文件

| 文件 | 内容 |
| --- | --- |
| `index.html` | 全部文字、插图和下载链接 |
| `style.css` | 样式；999.98 px 以下左右改成上下，639.98 px 以下是手机首屏 |
| `main.js` | 只管首屏：推分界线、光标过到另一边 |
| `assets/` | 图标、分享预览图和字体（只含页面用到的字，SIL OFL 1.1，见 `assets/fonts/OFL.txt`） |
| `vercel.json`、`.vercelignore` | Vercel 的缓存与收录设置、不上传的文件 |

没有脚本，或系统设了「减少动态效果」时，页面停在静止画面，内容照常能读。

## 常改的地方

- **换版本**：`index.html` 里的 4 个下载链接和 2 处文件大小一起改。
- **改文字**：正文的分句各包一个 `<span>`，这样只在分句之间换行。新字不在字体里时，检查会报「缺字」，按 `scripts/site.py` 开头的说明重新生成字体。
- **检查**：`python3 scripts/site.py check`，提交前的 `scripts/verify.sh` 会自动跑。

## 上传

合并到 main 不会自动更新网页，要手动上传。改完页面、检查通过后：

```bash
vercel deploy --prod --cwd site
```

不带 `--prod` 传的是测试版，不影响正式网址。换一台电脑时，先运行 `vercel login` 和 `vercel link --project fesilent-mouse --cwd site`。

## 正式公开前要办的事

1. **上游授权**：上游 MouseShare 没有开源许可证（见 `NOTICE.md`），公开推广和提供下载前，先拿到作者对代码和图标的授权。
2. **版本**：页面写了按真实尺寸对齐、状态胶囊、单按 Shift 切换中英文，这些是 0.2.5 的功能，而下载链接指向已发布的 0.2.4。先发布 0.2.5，再换链接和文件大小。
3. **macOS 最低版本**：安装包写的是 11，`REQUIREMENTS.md` 写的是 13。定下来后写进下载区。
4. **安装提示**：安装包签名后，删掉两段「第一次打开被系统拦下」的说明。
5. **搜索引擎收录**：`vercel.json` 里的 `X-Robots-Tag: noindex` 让搜索引擎先不收录，正式公开时删掉这一条。
