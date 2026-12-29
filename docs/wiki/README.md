# Publish the GitHub Wiki

[简体中文](#发布-github-wiki)

After documentation changes merge into `main`, sync both languages to the separate Wiki repository. You need write access to that repository. Use **Features → Wikis** in the repository settings to enable the feature. [Aurora Wiki](https://github.com/whitecostume/aurora-linux/wiki) · [GitHub Wiki documentation](https://docs.github.com/en/communities/documenting-your-project-with-wikis/adding-or-editing-wiki-pages)

## 发布 GitHub Wiki

[English](#publish-the-github-wiki)

文档改动合并到 `main` 后，将中英文同步到独立的 Wiki 仓库。维护者需要有 Wiki 仓库的写权限。可在仓库设置的 **Features → Wikis** 启用该功能。 [Aurora Wiki](https://github.com/whitecostume/aurora-linux/wiki) · [GitHub Wiki 文档](https://docs.github.com/en/communities/documenting-your-project-with-wikis/adding-or-editing-wiki-pages)

## Sync the pages / 同步页面

| Source file / 源文件 | Wiki file / Wiki 文件 |
| --- | --- |
| [docs/wiki/Home.md](Home.md) | `Home.md` |
| [docs/wiki/Home.zh-CN.md](Home.zh-CN.md) | `Home-zh-CN.md` |
| [docs/install.md](../install.md) | `Installation-Guide.md` |
| [docs/install.zh-CN.md](../install.zh-CN.md) | `安装指南.md` |
| [docs/usage.md](../usage.md) | `User-Guide.md` |
| [docs/usage.zh-CN.md](../usage.zh-CN.md) | `使用指南.md` |
| [docs/developing.md](../developing.md) | `Developer-Guide.md` |
| [docs/developing.zh-CN.md](../developing.zh-CN.md) | `开发指南.md` |

Run these commands in Bash from the Aurora source repository root. If you already have a Wiki checkout, pull its latest changes and substitute its path for `../aurora-linux-wiki`. The language links are rewritten to point to their matching Wiki pages.

从 Aurora 源码仓库根目录的 Bash 执行下列步骤。若已有 Wiki 工作副本，先拉取最新更改，再将 `../aurora-linux-wiki` 换成该副本的路径。命令会将语言切换链接改为指向对应的 Wiki 页面。

```bash
git clone https://github.com/whitecostume/aurora-linux.wiki.git ../aurora-linux-wiki
cp docs/wiki/Home.md ../aurora-linux-wiki/Home.md
cp docs/wiki/Home.zh-CN.md ../aurora-linux-wiki/Home-zh-CN.md
sed 's|(install\.zh-CN\.md)|(安装指南)|' docs/install.md > ../aurora-linux-wiki/Installation-Guide.md
sed 's|(install\.md)|(Installation-Guide)|' docs/install.zh-CN.md > ../aurora-linux-wiki/安装指南.md
sed -e 's|(usage\.zh-CN\.md)|(使用指南)|' -e 's|(install\.md)|(Installation-Guide)|' -e 's|(developing\.md)|(Developer-Guide)|' docs/usage.md > ../aurora-linux-wiki/User-Guide.md
sed -e 's|(usage\.md)|(User-Guide)|' -e 's|(install\.zh-CN\.md)|(安装指南)|' -e 's|(developing\.zh-CN\.md)|(开发指南)|' docs/usage.zh-CN.md > ../aurora-linux-wiki/使用指南.md
sed 's|(developing\.zh-CN\.md)|(开发指南)|' docs/developing.md > ../aurora-linux-wiki/Developer-Guide.md
sed 's|(developing\.md)|(Developer-Guide)|' docs/developing.zh-CN.md > ../aurora-linux-wiki/开发指南.md
git -C ../aurora-linux-wiki add -- Home.md Home-zh-CN.md Installation-Guide.md 安装指南.md User-Guide.md 使用指南.md Developer-Guide.md 开发指南.md
git -C ../aurora-linux-wiki diff --cached --check
git -C ../aurora-linux-wiki diff --cached
```

Review the diff before committing and pushing. Then open both Wiki home pages and all four guide pages to verify the links, including both directions of each language switch.

核对改动后提交并推送，再打开两种语言的 Wiki 首页和四篇指南，检查页面链接及双向语言切换。

```bash
git -C ../aurora-linux-wiki commit -m "Sync Aurora documentation"
git -C ../aurora-linux-wiki push
```
