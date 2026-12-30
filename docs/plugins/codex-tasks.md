# Codex 任务插件

岛仔的「Codex 任务」样例能显示本机 Codex 会话执行、待审批和完成状态。完成后保留未查看数量，点击任务行回到对应的 Codex 桌面会话。Windows 桌面版与岛仔使用同一个 App Server 时，可以在岛上直接处理共享会话的请求。

## 连接 Codex

1. 在集市安装「Codex 任务监控」，或在开发者工具导入 [Codex 任务样例](../../spike/examples/codex-tasks/plugin.json)。在授权页选择「接入或检查 Codex」。已有接入可以直接允许共享。
2. 检查事件数、程序位置和本机 `hooks.json` 路径。点「确认添加」只补齐缺少的事件，保留其他命令。文件在预览后发生变化时，需重新检查。随后点「允许并打开」。
3. 重开 Codex，在桌面版的 Hooks 审核入口或命令行 `/hooks` 中核对并信任岛仔。开始一轮本地任务，收到真实事件后任务页显示进度。[Codex Hooks 官方说明](https://developers.openai.com/codex/hooks)
4. 在插件设置关闭「Codex 任务」即可停止向该插件共享。要停止本机调用，点「接入或检查 Codex」后确认撤回，再重开 Codex。撤回只移除本程序创建且未被修改的条目，手动添加的命令请在 Codex 管理。多个插件共用同一个接入时，撤回影响全部使用者。

使用 `CODEX_HOME` 时需让两个程序使用相同的目录。默认是 `%USERPROFILE%\.codex`。岛仔接收本机事件后只保留任务标识、状态和时间。插件获得匿名任务标识，不能提交自定义命令、修改 Codex 信任设置或读取原始任务正文。

「Codex 任务监控」另有「使用已有统计助手」选项。已运行 CodexBridge 的用户可选择读取本机 `127.0.0.1:17863/codex` 返回的会话标识、项目、用量和额度，切换会停止任务订阅共享。账号额度另行授权，切换来源不会替用户运行外部程序。

本机命令 Hook 适用于在本机编排和执行的 Codex 会话。仅连接 Hook 时，待审批表示 Codex 已发出 `PermissionRequest`，请回到原客户端处理。点击任务成功表示 Windows 已将链接交给 Codex，由 Codex 打开该会话。[Codex Hooks 运行范围](https://developers.openai.com/codex/hooks#hooks-with-cloud-orchestration)

## Windows 桌面共享会话

正式版便携包提供 `daozai-codex-adapter.exe`，按需解压到固定目录。使用应用内更新升级岛仔时，可从同版本便携包替换适配器。

桌面端启动适配器和岛仔连接同一个带认证的本机 App Server。桌面端启动时通过 `CODEX_CLI_PATH` 选择 `daozai-codex-adapter.exe`。适配器和岛仔进程使用相同的 `DAOZAI_CODEX_APP_SERVER_URL` 和 `DAOZAI_CODEX_APP_SERVER_TOKEN_FILE`。前者为 `ws://127.0.0.1:<端口>`，后者为只由当前用户访问的令牌文件绝对路径。桌面端还需设置 `DAOZAI_CODEX_REAL_CLI` 为商店版自带 `codex.exe` 的绝对路径，供 CLI 探测等命令使用。

启用并授权「Codex 任务」后，在岛上点「待处理」查看共享会话的请求。可提交选项或自填答案，以及支持的单次命令、文件操作审批。范围授权的同意和密文问题请在原会话里处理。选择后由岛仔提交至原请求，另一端处理完成也会同步消除待办。桌面端重新连接到同一个 App Server 时，可以恢复该会话。切换 App Server 后可以读取已保存的会话，正在等待审批或答案的轮次仍由原 App Server 持有。

本机 App Server 可用下列命令监听回环地址。`<令牌文件>` 使用两端共享的绝对路径，`<端口>` 与 `DAOZAI_CODEX_APP_SERVER_URL` 一致。

```powershell
& $env:DAOZAI_CODEX_REAL_CLI app-server --listen 'ws://127.0.0.1:<端口>' `
    --ws-auth capability-token --ws-token-file '<令牌文件>'
```

在安装了商店版 Codex、PowerShell 7.4 和 Python `websockets` 的机器上，可用[隔离联调脚本](../../scripts/start-codex-shared-desktop-test.ps1)启动固定测试会话。将下面两个路径替换为同一构建目录中的程序。`-Kind approval` 改用模拟命令审批。脚本输出测试目录、进程 ID 和会话 ID，`mock-events.jsonl` 记录请求和处理结果。

```powershell
./scripts/start-codex-shared-desktop-test.ps1 -Adapter 'D:/测试目录/daozai-codex-adapter.exe' `
    -Island 'D:/测试目录/daozai.exe' -Kind choice -Waiting
```

脚本使用独立的桌面端和岛仔数据目录。展开测试岛仔，在「Codex 任务 → 待处理」提交选择，模拟服务随后结束测试轮次。关闭测试桌面后，用脚本返回的 `-RunId` 再启动可连接同一个测试会话。

## 插件接口

- `owner: "status"` 的 JS 插件同时声明 `status.page` 和 `codex.tasks`。用户授权后，`refresh(input)` 读取 `input.codexTasks`。快照变化时岛仔会安排刷新。
- `connected` 表示宿主收到过最近 24 小时内的本机 Hook 记录。每个任务包含 `id`、`title`、`status`、`updatedAt` 和 `completedAt`。时间是 Unix 毫秒，未观察到 `Stop` 时 `completedAt` 为 `null`。状态为 `running`、`waitingApproval`、`completed` 或 `unknown`。显示名由宿主按任务标识生成。
- 通过 `action` 能力注册可点击的任务行，用户点击后由 `action(input)` 返回 `{openCodexTask: {id}}`。岛仔按当前快照核对标识及授权，再把该会话交给 Codex。快照保留最近八条任务，超过 24 小时的记录失效。
- 完成提醒沿用 `notice` 和岛仔的提醒设置，常驻用 `island.pinned`。若同一轮有其他 Stop Hook 要求 Codex 继续，岛仔会随着后续 Hook 更新状态。

岛仔 Hook 只保存本机线程标识、轮次标识、状态和时间。插件得到用于展示的任务数据，不读取提示词、回复、命令、工作目录或登录凭据。
