# Airhand 2.6.0 测试版 · 中继管理与用量

## 升级边界

主服务器继续负责设备登记、配对、信令、原有中继和重连。先备份原有证书、私钥、SQLite 数据库及服务配置。使用原来的 AIRHAND_CERT、AIRHAND_KEY、AIRHAND_DB 路径和监听地址，避免更换服务器身份。替换主服务器进程时现有会话可能重连。已有客户端可以继续使用原路径。

附加媒体路径需要两端及主服务器支持 2.6。网页控制端需要同时更新网页后端和静态资源，浏览器到网页后端仍走 WebSocket。附加节点只转发画面和声音，不能代替主服务器注册或支持主服务器宕机后的新会话。未启用附加节点时，保留原先的 P2P 和主服务器中继。

## 在主服务器启用管理页

适用于 Linux x64 原生进程。管理页内嵌在 airhand-server，独立于网页控制端。

1. 准备仅服务账户可读写的配置目录，例如 /var/lib/airhand，权限 0700。给服务新增两个环境变量。AIRHAND_ROUTES_FILE 指向该目录下的 airhand-routes.json。AIRHAND_ADMIN_TOKEN 使用独立随机值，可用 `openssl rand -hex 32` 生成。请在服务端私密环境文件中保存，权限 0600。不要提交到 Git。
2. 首次可以不创建 JSON 文件。服务启动后只在 127.0.0.1:9466 监听管理页。首次保存时写出配置。长期凭证以明文存放在权限 0600 的配置文件中，请保护备份。未设置 AIRHAND_ROUTES_FILE 时不启用本功能。启动时配置文件不合法会关闭附加节点，主服务继续运行。
3. 在自己电脑执行 `ssh -N -L 127.0.0.1:9466:127.0.0.1:9466 user@server`，把 user@server 换成 SSH 账户和主机。打开 http://127.0.0.1:9466/ 并输入管理员令牌。不需要对公网开放 9466。容器内的 127.0.0.1 属于容器网络，请在同一网络命名空间转发，不能只靠普通 Docker 端口映射。
4. 在授权设备中填入已在此主服务器绑定的六位固定控制码。临时控制码不能申请附加节点凭证。移除授权会停止后续签发，已签发凭证仍可能有效。

## Cloudflare TURN

1. 在 Cloudflare 控制台的 Realtime → TURN Server 创建 TURN Key。在主服务器管理页点击「添加 TURN Key」，填 Key ID 和 Secret。可以保存最多 32 个 Key，选中一个再保存。一个会话两端使用同一 Key 签发的不同短期凭证。切换在下一次申请凭证时生效，不强制中断已建立的连接。删除本地配置不会撤销 Cloudflare 上的 Key。
2. 展开「配置用量查询权限」。填入对应 Cloudflare Account ID 和限定该账户的 Account Analytics 只读 API Token。这与管理员令牌、TURN Key Secret 是三种不同的凭证。保留原账户时，密钥或令牌留空即可沿用。客户端不需要这些长期凭证。
3. 保存后点击「刷新用量」。服务端通过 Cloudflare GraphQL 查询本月 UTC 统计，显示每个 Key 的上行和下行、账户 TURN 合计。一个管理实例查询一个 Cloudflare 账户。合计包括该账户其他 TURN Key，不含 SFU。没有记录不等于零用量，查询失败时不要据此判断还有免费额度。此版本不自动限额、扣费或创建云端 Key。
4. TURN 和 SFU 共享每月前 1,000 GB 免费额度。增加同一账户的 Key 不会增加额度。请以实际合同和 Cloudflare 账单为准。

[创建凭证](https://developers.cloudflare.com/realtime/turn/generate-credentials/) · [用量接口](https://developers.cloudflare.com/realtime/turn/analytics/) · [价格](https://developers.cloudflare.com/realtime/sfu/platform/pricing/)

## 其他 VPS 和客户端

- VPS 节点使用支持 TURN REST 共享密钥鉴权的 coturn，例如使用 use-auth-secret 和 static-auth-secret。每个节点使用不同的强随机密钥，保证时钟同步。使用公网 IPv4、UDP 监听端口及中继端口范围，确保两端分配的中继地址之间可通信。按环境配置流量、用户限额和目标地址限制，禁止访问内网和云元数据。原有 Airhand 的 UDP 4433 服务不能直接当作 TURN 使用。
- 管理页点击「添加 VPS 节点」，设置节点 ID、公网 IPv4:端口及共享密钥。Cloudflare 和其他 VPS 合计最多 6 条候选线路。不要用主服务器的私钥作为共享密钥。
- 客户端打开「设置 → 服务器」。添加主服务器用于选择控制码所属的服务器。在选中的主服务器下点击「添加中继节点」，填 cloudflare 或管理员提供的节点 ID。配置按服务器地址本地保存。使用自动模式并重新连接。测试版中「仅中转」沿用原行为，只使用主服务器。
- 自动模式继续在直连和主中继之间选路，同时测量 TURN 数据报往返时间、抖动、未收到的回包。原中继基准使用两段 QUIC RTT 估算，非精确业务时延。候选稳定占优后才切换，失败时回到原路径或可用候选。备用探测也会产生少量流量。短期凭证有效期一小时，约 50 分钟重建附加链路，期间可短暂回到原路径。
- 实测时查看顶部线路名称。建议同时测试 P2P、关闭某个测试节点后的回退、长会话轮换和 Cloudflare 实际账单。当前通过本地 TURN 回环和模拟统计测试，尚未验证真实 Cloudflare 账户、跨地区 VPS 或 Windows 实机远控。请先使用测试设备。
