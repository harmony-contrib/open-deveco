# `open-deveco-agc-adapter` 模块说明

独立可执行程序（GPL-3.0），基于华为公开的 **AppGallery Connect (AGC) Connect API**（OAuth2 `client_credentials` 模式）实现 Open-DevEco 的外部调试签名适配协议。该模块与 `open-deveco-build` 及 `open-deveco-ui` 完全解耦，不向核心工作区或工程文件写入任何凭据。

## 前置准备

1. 在华为 AppGallery Connect 后台进入 **用户与访问 → API 密钥 → Connect API**，创建 API 客户端并获取 `Client ID` 与 `Client Secret`（需具备调试证书、设备与 Profile 管理权限）。
2. 在 AGC 后台确认目标应用包名（`bundle`）已创建，以便查询 `appId`。

## 凭据管理

默认使用操作系统凭据库（通过 `keyring` 适配 macOS Keychain、Windows Credential Manager 与 Linux Secret Service），不落明文文件：

```bash
# 交互式录入 Client ID / Client Secret（也可通过 stdin 传入单行 JSON）
open-deveco-agc-adapter login

# 查看当前配置状态（不回显 secret 或 token）
open-deveco-agc-adapter status

# 清除系统凭据库中的凭据
open-deveco-agc-adapter logout
```

`login` 也可直接从标准输入读取 JSON 对象（支持按 `teamId` / `teamName` 保存多个团队的客户端凭据）：

```json
{"clientId":"<id>","clientSecret":"<secret>","deviceType":4,"teamId":"<team-id>","teamName":"Example Corp"}
```

其中 `deviceType` 为 AGC 设备类型编号（默认 `4` 手机；常见值 `5` 平板、`19` PC / 2-in-1）。

在无头或 CI 环境中可通过环境变量覆盖（必须同时设置 ID 与 Secret）：

- `AGC_CLIENT_ID`
- `AGC_CLIENT_SECRET`
- `AGC_DEVICE_TYPE`（可选，正整数）
- `AGC_TEAM_ID` / `AGC_TEAM_NAME`（可选，用于在界面团队下拉框中展示）

## 接入 Open-DevEco

将编译得到的 `open-deveco-agc-adapter`（Windows 为 `open-deveco-agc-adapter.exe`）放到工程目录之外，然后通过以下任一方式配置绝对路径：

- **设置界面**：`设置 → 构建、执行、部署 → AppGallery Connect → AGC 适配器路径`
- **环境变量**：`OPEN_DEVECO_AGC_CLI=/abs/path/to/open-deveco-agc-adapter`

协议细节与宿主校验规则见 [构建与签名模块](module-build.md#agc-云服务适配器)。

## 支持的操作

| 操作 | 协议 | 说明 |
| --- | --- | --- |
| `list-teams` | 签名适配 JSON | 返回已配置的团队列表 `{"teams":[{"id","name"}]}`，供界面团队下拉框切换 |
| `list-apps` | 签名适配 JSON | 按传入 `bundles` 调用 `/api/publish/v2/appid-list` 查询已注册应用 |
| `register-device` | 签名适配 JSON | 查询 `/api/publish/v2/device/list`，若 UDID 未注册则调用 `POST /api/publish/v2/device` |
| `issue-debug-certificate` | 签名适配 JSON | 调用 `POST /api/publish/v3/cert`（`certType: 1`）并下载 `.cer` PEM（不自动删除账号已有证书） |
| `issue-debug-profile` | 签名适配 JSON | 查询 `appId`、`deviceId` 与匹配证书 SHA-256 的 `certId`，调用 `POST /api/publish/v3/provision`（`provisionType: 1`）下载 `.p7b` |
| `cloud-account` | 云服务信封 | 返回脱敏后的客户端标签或 `null` |
| `cloud-sign-out` | 云服务信封 | 清除系统凭据库中的凭据 |

## 安全边界与限制

- 仅允许访问 `https://` 端点及下载链接，拒绝内嵌凭据 URL 与 HTTP 重定向。
- `access_token` 仅缓存在进程内存中，不落盘、不输出到日志或错误信息。
- 本适配器当前面向 API 客户端 `client_credentials` 模式与调试签名签发；发布证书申请、远程代签与 APP 上传分发不在当前范围内。
- CSR、密钥库生成、证书公钥校验、`.p7b` 校验和 HAP/APP 签名均由 `open-deveco-build` 使用纯 Rust `hapsigner` 本地完成，无需 JRE。

## 测试

```bash
cargo test -p open-deveco-agc-adapter -- --test-threads=1
```

单元测试使用本地回环 mock HTTP 服务与内存凭据库覆盖 token 缓存、设备查重与注册、证书申请与 `.p7b` 下载、凭据脱敏和 HTTPS 校验，无需联网或真实华为账号。
