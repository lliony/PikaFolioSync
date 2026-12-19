"""使用本机 Chrome 验证嵌入网页的配对、前台收发与重复跳过。"""
import os
from pathlib import Path
from zipfile import ZipFile
from playwright.sync_api import sync_playwright


def any_file(page):
    root = Path(os.environ["TEST_ROOT"])
    page.get_by_label("6 位连接口令").fill(os.environ["TEST_PIN"])
    page.get_by_label("设备名（可选）").fill("平板电脑")
    page.get_by_role("button", name="连接", exact=True).click()
    page.get_by_text("已连接", exact=True).wait_for()
    picker = page.locator("input[type=file]")
    assert picker.count() == 1 and picker.get_attribute("accept") is None
    assert page.evaluate("localStorage.deviceName") == "平板电脑"
    keys, cancelled, chunks, original = [], [], [], []

    def inspect(request):
        if request.method == "DELETE":
            cancelled.append(request.url.rsplit("/", 1)[1])
        if request.url.endswith("/original"):
            original.append(request.url)

    def lose_first(route):
        keys.append(route.request.headers["x-batch-key"])
        if len(keys) in (1, 3):
            assert route.fetch().ok
            route.fulfill(status=503, body="建批回执丢失")
        else:
            route.continue_()

    def lose_complete(route):
        assert route.fetch().ok
        route.fulfill(status=503, body="完成回执丢失")

    def interrupt(route):
        chunks.append(route.request.url)
        if chunks[-1].endswith("/1") and chunks.count(chunks[-1]) == 1:
            route.fulfill(status=400, body="模拟断点")
        else:
            route.continue_()

    page.on("request", inspect)
    page.route("**/transfers", lose_first)
    page.route("**/transfers/*/complete", lose_complete)
    page.route("**/chunks/*", interrupt)
    data = b"hello" + bytes(4194304)
    files = [{"name": name, "mimeType": "application/octet-stream", "buffer": data}
             for name in ["Makefile", "report.bin"]]
    retry = page.get_by_role("button", name="重试发送", exact=True)
    picker.set_input_files(files)
    page.get_by_text("建批回执丢失").wait_for()
    retry.click()
    page.get_by_text("模拟断点").wait_for()
    page.unroute("**/chunks/*", interrupt)
    retry.click()
    page.get_by_text("完成回执丢失").wait_for()
    page.route("**/transfers/*", lambda route: route.fulfill(status=500, body="查询暂时失败"), times=1)
    retry.click()
    page.get_by_text("查询暂时失败").wait_for()
    retry.click()
    page.get_by_text("发送完成 · 新增 2 个文件", exact=True).wait_for()
    assert len(keys) == 2 and keys[0] == keys[1]
    assert len([u for u in chunks if u.endswith("/0")]) == 2
    for f in files:
        assert (root / f["name"]).read_bytes() == data
    assert not list(root.glob("* (1)*"))

    page.locator("section").last.evaluate("""el => {
        const dt = new DataTransfer()
        dt.items.add(new File(['drop'], 'drag.txt'))
        el.dispatchEvent(new DragEvent('drop', {dataTransfer: dt, bubbles: true}))
    }""")
    page.get_by_text("建批回执丢失").wait_for()
    page.get_by_role("button", name="清除").click()
    page.get_by_text("已连接", exact=True).wait_for()
    assert cancelled == [keys[2]] and keys[2] != keys[0]
    assert not (root / "drag.txt").exists()

    page.get_by_text("接收文件", exact=True).click()
    page.get_by_text("等待电脑共享文件").wait_for()
    (root / "publish").touch()
    page.get_by_text("docs/readme.txt", exact=True).wait_for()
    page.get_by_text("large.jpg", exact=True).wait_for()
    page.get_by_role("button", name="JPG", exact=True).click()
    page.get_by_text("原图超过 16 MB，请直接下载").wait_for()
    tickets = []

    def count_ticket(route):
        tickets.append(route.request.url)
        route.continue_()

    def stub_download(route):
        route.fulfill(status=200, headers={"content-type": "application/octet-stream"}, body=b"ok")

    page.route("**/api/v1/shares/current/ticket/*", count_ticket)
    page.route("**/api/v1/download/*", stub_download)
    page.get_by_role("button", name="全选", exact=True).click()
    page.get_by_text("下载所选 · 3", exact=True).click()
    page.get_by_text("已逐个交给浏览器保存（共 3 个文件）").wait_for()
    assert len(tickets) == 3 and not original
    page.unroute("**/api/v1/shares/current/ticket/*", count_ticket)
    page.unroute("**/api/v1/download/*", stub_download)
    page.get_by_role("button", name="取消全选", exact=True).click()
    first = page.locator("article").filter(has_text="docs/readme.txt")
    page.route("**/ticket/*", lambda route: route.fulfill(status=403), times=1)
    first.get_by_text("下载", exact=True).click()
    page.get_by_text("文件列表已更新").wait_for()
    assert page.evaluate("!!sessionStorage.token")
    with page.expect_download() as result:
        first.get_by_text("下载", exact=True).click()
    assert result.value.path().read_bytes() == b"hello"
    page.get_by_label("docs/readme.txt", exact=True).check()
    page.get_by_label("src/Makefile", exact=True).check()
    with page.expect_download() as result:
        page.get_by_text("下载所选 · 2", exact=True).click()
    with ZipFile(result.value.path()) as archive:
        assert archive.namelist() == ["docs/readme.txt", "src/Makefile"]
        assert archive.read("src/Makefile") == b"test"
    (root / "replace").touch()
    page.get_by_text("src/changed.txt", exact=True).wait_for()
    page.get_by_text("下载所选 · 0", exact=True).wait_for()
    (root / "disconnect").touch()
    page.get_by_text("连接已断开", exact=True).wait_for()
    page.get_by_label("6 位连接口令").wait_for()
    assert not page.evaluate("sessionStorage.token")
    assert page.locator("article").count() == 0


with sync_playwright() as pw:
    browser = pw.chromium.launch(channel="chrome", headless=True)
    page = browser.new_page(viewport={"width": 390, "height": 844})
    page.set_default_timeout(8000)
    page.on("pageerror", lambda e: print(e, flush=True))
    page.goto(os.environ["TEST_URL"])
    if os.environ.get("TEST_PIN"):
        any_file(page)
        browser.close()
        raise SystemExit(0)
    photo = {"name": "sample.jpg", "mimeType": "image/jpeg",
             "buffer": b"\xff\xd8\xff\xe0" + bytes(4194304) + b"\xff\xd9"}
    for expected in [
        "发送完成 · 新增 1 个文件",
        "发送完成 · 新增 0 个文件（跳过 1 个已存在）",
    ]:
        page.locator("input[type=file]").first.set_input_files(photo)
        page.get_by_role("button", name="发送照片", exact=True).click()
        page.get_by_text(expected, exact=True).wait_for()
    retry_photo = {
        "name": "retry.jpg",
        "mimeType": "image/jpeg",
        "buffer": b"\xff\xd8\xff\xe0retry\xff\xd9",
    }
    fail_once = {"hit": False}

    def fail_complete(route):
        if not fail_once["hit"]:
            fail_once["hit"] = True
            route.fulfill(status=500, body="模拟网络中断")
        else:
            route.continue_()

    page.route("**/api/v1/transfers/*/complete", fail_complete)
    page.locator("input[type=file]").first.set_input_files(retry_photo)
    page.get_by_role("button", name="发送照片", exact=True).click()
    page.get_by_text("模拟网络中断").wait_for()
    page.get_by_role("button", name="重试发送", exact=True).click()
    page.get_by_text("发送完成 · 新增 1 个文件", exact=True).wait_for()
    page.unroute("**/api/v1/transfers/*/complete", fail_complete)
    page.reload()
    page.get_by_text("接收照片").click()
    with page.expect_download() as result:
        page.get_by_role("button", name="下载", exact=True).click()
    assert result.value.path().read_bytes() == b"\xff\xd8\xffabc"
    browser.close()
