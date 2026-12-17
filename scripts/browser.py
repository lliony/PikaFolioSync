"""使用本机 Chrome 验证嵌入网页的配对、前台收发与重复跳过。"""
import os
from playwright.sync_api import sync_playwright

with sync_playwright() as pw:
    browser = pw.chromium.launch(channel="chrome", headless=True)
    page = browser.new_page(viewport={"width": 390, "height": 844})
    page.set_default_timeout(8000)
    page.on("pageerror", lambda e: print(e, flush=True))
    page.goto(os.environ["TEST_URL"])
    photo = {"name": "sample.jpg", "mimeType": "image/jpeg",
             "buffer": b"\xff\xd8\xff\xe0" + bytes(4194304) + b"\xff\xd9"}
    for count in [1, 0]:
        page.locator("input[type=file]").first.set_input_files(photo)
        page.get_by_text(f"发送剩余 {count} 个文件").click()
        page.get_by_text(f"发送完成 · 新增 {count} 个文件").wait_for()
    page.reload()
    page.get_by_text("接收照片").click()
    with page.expect_download() as result:
        page.get_by_role("button", name="下载", exact=True).click()
    assert result.value.path().read_bytes() == b"\xff\xd8\xffabc"
    browser.close()
