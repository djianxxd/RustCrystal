# RustCrystal Tools

工具集包含资源库编辑器、资源浏览器和补丁管理工具。补丁管理工具的完整性机制如下。

## 补丁完整性

发布时会在旧版 `PList.gz` 旁生成 `PList.integrity.json`：

- `plistSha256`：当前 `PList.gz` 原始字节的 SHA-256；
- `files`：每个客户端文件未压缩内容的 SHA-256 与长度；
- `signature`：可选的 Ed25519 签名，签名内容由 `version`、`plistSha256` 和排序后的文件哈希表确定。

旧版 `PList.gz` 二进制格式保持不变，旧客户端可以继续读取并忽略完整性清单。

`PatchAdmin.json` 新增两个可选字段：

- `PublicKey`：32 字节 Ed25519 公钥，Base64 或 64 位十六进制。配置后，比较、发布、下载都会强制验证清单签名；远端缺少完整性清单也会拒绝。
- `SigningKeyFile`：32 字节 Ed25519 私钥种子文件路径。配置后发布时自动签名。若配置了 `PublicKey` 但未配置私钥，则拒绝发布未签名清单。

未配置 `PublicKey` 时仍会校验 PList 哈希与逐文件 SHA-256，但这只能发现损坏/交错发布，不能证明来源；生产环境应同时配置公钥。

## 密钥

私钥种子可以使用 OpenSSL 生成：

```powershell
openssl rand -base64 32 > patch-signing.key
```

使用内置小工具从私钥推导可填入 `PublicKey` 的公钥：

```powershell
cargo run -p rustcrystal-tools --bin patcher-pubkey -- patch-signing.key
```

私钥文件应仅保存在发布机，不能上传到补丁服务器。`SigningKeyFile` 保存的是路径，不是私钥内容；不要把私钥内容填入公开配置。

## 下载校验

配置或未配置公钥时，下载流程都会在替换客户端正式文件前验证：

1. `PList.integrity.json` 的文件集合与 `PList.gz` 完全一致；
2. `plistSha256` 与下载到的 PList 一致；
3. 每个文件解压后的长度和 SHA-256 与清单一致；
4. 写了临时文件并 `fsync` 后才替换目标文件。

## 兼容与边界

## 版本化发布（VersionedRelease）

设置项 `VersionedRelease` 默认开启。发布时除继续更新旧版 `PList.gz` 外，还会生成版本化发布层：

- `objects/<sha256>`：不可变内容对象，按文件未压缩内容的 SHA-256 命名；已存在且长度一致时复用。
- `releases/<manifestSha256>.json`：版本化清单，记录每个客户端路径对应的对象哈希和长度，并可选签名。
- `PList.release.json`：根目录唯一发布指针，包含清单哈希并可单独签名。

发布顺序是先上传全部缺失对象、再上传不可变清单、最后暂存并切换指针。新客户端读取时优先使用指针，并校验“指针签名 → 清单哈希 → 清单签名 → 对象哈希”；清单或对象不一致时直接拒绝，不读取旧版固定路径内容。

`PatchAdmin` 的“下载远端数据”在指针存在时走版本化下载：按对象哈希读取、校验、写入临时文件、`fsync` 后替换客户端文件。

边界：

- 旧版使用 `PList.gz` 的自动更新客户端仍只能读取固定路径的兼容发布层，无法获得版本化指针的原子切换保证；它们需要改用版本化读取协议。
- 版本化下载器未保存本地已安装版本状态，因此不能检测服务端回滚到更早的合法签名指针；如需防回滚，应保存最后接受的时间戳/版本号。
- 旧内容对象暂不做自动垃圾回收。
