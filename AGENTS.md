# 快传项目约定

- 桌面入口与图库逻辑在主应用。传输协议、文件安全和手机页面在此仓库维护。
- 手机页面修改后在 mobile-web 运行 npm run build，禁止手改嵌入的网页产物。
- 按 README 执行验证，涉及传输或权限时补跑回环和浏览器用例。主应用的依赖副本通过 scripts/vendor.sh 更新。
- 项目治理任务交付前运行 python3 ~/.agents/skills/ai-project-standards/scripts/validate-project-standards.py --root .，退出码非 0 阻断交付。
