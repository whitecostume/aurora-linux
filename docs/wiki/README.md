# 发布 GitHub Wiki

在 Aurora 源码仓库提交文档修改，合并到 `main` 后同步 GitHub Wiki。Wiki 使用独立 Git 仓库，维护者需要该仓库的写权限。仓库设置中的 **Features → Wikis** 控制是否启用此功能。 [Aurora Wiki](https://github.com/whitecostume/aurora-linux/wiki) · [GitHub Wiki 文档](https://docs.github.com/en/communities/documenting-your-project-with-wikis/adding-or-editing-wiki-pages)

| 源文件 | Wiki 文件 |
| --- | --- |
| [docs/wiki/Home.md](Home.md) | `Home.md` |
| [docs/install.md](../install.md) | `安装指南.md` |
| [docs/developing.md](../developing.md) | `开发指南.md` |

从 Aurora 源码仓库根目录的 Bash 执行下列步骤。若已经有 Wiki 工作副本，请先拉取最新更改，再将命令中的 `../aurora-linux-wiki` 换成该副本的路径。

```bash
git clone https://github.com/whitecostume/aurora-linux.wiki.git ../aurora-linux-wiki
cp docs/wiki/Home.md ../aurora-linux-wiki/Home.md
cp docs/install.md ../aurora-linux-wiki/安装指南.md
cp docs/developing.md ../aurora-linux-wiki/开发指南.md
git -C ../aurora-linux-wiki add -- Home.md 安装指南.md 开发指南.md
git -C ../aurora-linux-wiki diff --cached --check
git -C ../aurora-linux-wiki diff --cached
```

核对改动后提交、推送，再打开 Wiki 首页和两个指南，确认页面及页面内链接均可访问。

```bash
git -C ../aurora-linux-wiki commit -m "Sync Aurora documentation"
git -C ../aurora-linux-wiki push
```
