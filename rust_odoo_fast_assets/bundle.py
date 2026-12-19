import base64
import logging
import os
from collections import defaultdict

from odoo.addons.base.models.assetsbundle import AssetsBundle, WebAsset
from odoo.tools.misc import file_path

from .rust_bridge import RustBuildError, inspect_binary, run_rust

_logger = logging.getLogger(__name__)

STYLE_EXTENSIONS = ("css", "scss", "sass", "less")
BINARY_EXTENSIONS = ("woff", "woff2")


class DummyAttachment:
    def __init__(self, url="/web/assets/compare"):
        self.url = url
        self.raw = b""

    def write(self, values):
        self.raw = values.get("raw", b"")
        return True

    def __getitem__(self, index):
        return self

    def __len__(self):
        return 1


class CaptureBundle(AssetsBundle):
    """Собрать исходный Python-результат без записи во вложения."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.captured = {}

    def get_attachments(self, extension, ignore_version=False):
        return self.env["ir.attachment"]

    def save_attachment(self, extension, content):
        self.captured[extension] = content
        return DummyAttachment(self.get_asset_url(unique="compare", extension=extension))


class RustAssetsBundle(AssetsBundle):
    def generate_xml_bundle(self):
        if self._python_fallback:
            return super().generate_xml_bundle()
        status = inspect_binary()
        if not status["ok"]:
            self._log_missing(status)
            return super().generate_xml_bundle()
        try:
            result = self._compile("xml")
        except (FileNotFoundError, RustBuildError, OSError) as exc:
            return self._handle_crash(exc, super().generate_xml_bundle)
        return result.get("content") or ""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self._rust_cache = {}
        self._python_fallback = False

    def js(self):
        if self._python_fallback:
            return super().js()
        return self._serve("js", "js", super().js)

    def css(self):
        if self._python_fallback:
            return super().css()
        attachments = self._serve("css", "css", super().css)
        return attachments

    def xml(self):
        if self._python_fallback:
            return super().xml()
        status = inspect_binary()
        if not status["ok"]:
            self._log_missing(status)
            return super().xml()
        try:
            result = self._compile("xml")
        except (FileNotFoundError, RustBuildError, OSError) as exc:
            return self._handle_crash(exc, super().xml)
        blocks = result.get("xml_blocks")
        if blocks is None:
            return self._handle_crash(RustBuildError("xml_blocks missing"), super().xml)
        return blocks

    def bin(self, extension):
        if self._python_fallback:
            return super().bin(extension)
        for binary in self.binaries:
            if binary.extension != extension:
                continue
            is_minified = not self.is_debug_assets
            save_ext = f"min.{extension}" if is_minified else extension
            attachments = self.get_attachments(save_ext)
            if attachments:
                return attachments
            status = inspect_binary()
            if not status["ok"]:
                self._log_missing(status)
                return super().bin(extension)
            try:
                result = self._compile("bin", binary_extension=extension)
            except (FileNotFoundError, RustBuildError, OSError) as exc:
                return self._handle_crash(exc, lambda: super(RustAssetsBundle, self).bin(extension))
            raw = base64.b64decode(result["content_b64"])
            return self.save_attachment(save_ext, raw)
        return self.env["ir.attachment"]

    def _serve(self, kind, asset_type, fallback):
        is_minified = not self.is_debug_assets
        extension = f"min.{kind}" if is_minified else kind
        attachments = self.get_attachments(extension)
        if attachments:
            return attachments[0] if kind == "js" else attachments

        status = inspect_binary()
        if not status["ok"]:
            self._log_missing(status)
            return self._run_python_fallback(fallback)

        try:
            result = self._compile(kind)
        except (FileNotFoundError, RustBuildError, OSError) as exc:
            handled = self._handle_crash(exc, fallback)
            return handled

        if kind == "css" and result.get("css_errors"):
            self.css_errors.extend(result["css_errors"])
            content = self._css_with_errors(extension, "\n".join(self.css_errors))
            self._compare_with_python(kind, content, result.get("map"))
            return self.save_attachment(extension, content)

        content = result.get("content") or ""
        map_attachment = None
        if not is_minified and result.get("map") is not None:
            map_ext = f"{kind}.map"
            map_attachment = self.get_attachments(map_ext) or self.save_attachment(map_ext, "")
            raw_map = result["map"].encode("utf-8") if isinstance(result["map"], str) else result["map"]
            map_attachment.write({"raw": raw_map})
            content = self._rewrite_sourcemap_url(content, map_attachment.url)
        self._compare_with_python(kind, content, result.get("map"))
        attachment = self.save_attachment(extension, content)
        if kind == "js":
            return attachment[0]
        return attachment

    def _compile(self, output, binary_extension=None):
        cache_key = (output, binary_extension, self.is_debug_assets, self.rtl, self.autoprefix)
        if cache_key in self._rust_cache:
            return self._rust_cache[cache_key]
        payload = self._payload(output, binary_extension)
        result = run_rust(payload)
        self._rust_cache[cache_key] = result
        return result

    def _payload(self, output, binary_extension=None):
        files = []
        css_urls = {}
        if self.binaries:
            definition_bundles = defaultdict(list)
            for binary in self.binaries:
                definition_bundles[binary.definition_bundle].append(binary)
            for definition_bundle, bins in definition_bundles.items():
                links = self.env["ir.qweb"].with_context(**self.assets_params)._get_asset_links(
                    definition_bundle, binary=True
                )
                for link, binary in zip(links, bins):
                    css_urls.setdefault(binary.name, link)

        for asset in list(self.javascripts) + list(self.templates) + list(self.stylesheets) + list(self.binaries):
            files.append(self._serialize_asset(asset))

        bootstrap_path = ""
        try:
            bootstrap_path = file_path("web/static/lib/bootstrap/scss")
        except FileNotFoundError:
            bootstrap_path = ""

        rtlcss_config = ""
        try:
            rtlcss_config = file_path("base/data/rtlcss.json")
        except FileNotFoundError:
            rtlcss_config = ""

        import odoo.addons
        addon_paths = [path for path in odoo.addons.__path__ if path]

        return {
            "bundle": self.name,
            "output": output,
            "binary_extension": binary_extension,
            "css": self.has_css,
            "js": self.has_js,
            "binary": self.has_binary,
            "debug_assets": self.is_debug_assets,
            "rtl": self.rtl,
            "autoprefix": self.autoprefix,
            "css_urls": css_urls,
            "bootstrap_path": bootstrap_path,
            "rtlcss_config": rtlcss_config,
            "addon_paths": addon_paths,
            "asset_url": self.get_asset_url(unique="debug" if self.is_debug_assets else ANY_PLACEHOLDER),
            "sourcemap_url": self.get_asset_url(
                unique="debug" if self.is_debug_assets else ANY_PLACEHOLDER,
                extension=f"{output}.map" if output in ("js", "css") else "%",
            ),
            "files": files,
        }

    def _serialize_asset(self, asset):
        extension = ""
        if asset.url and "." in asset.url:
            extension = asset.url.rpartition(".")[2]
        elif getattr(asset, "extension", ""):
            extension = asset.extension
        item = {
            "url": asset.url or "",
            "name": asset.name,
            "extension": extension,
            "inline": asset.inline or "",
            "definition_bundle": getattr(asset, "definition_bundle", "") or "",
        }
        if extension in BINARY_EXTENSIONS or asset.__class__.__name__ == "BinaryAsset":
            raw = asset._fetch_content()
            if isinstance(raw, str):
                raw = raw.encode("utf-8")
            item["content_b64"] = base64.b64encode(raw or b"").decode("ascii")
            item["kind"] = "binary"
        else:
            item["content"] = self._raw_text(asset)
            if extension in STYLE_EXTENSIONS:
                item["kind"] = extension
            elif extension == "xml":
                item["kind"] = "xml"
            else:
                item["kind"] = "js"
        return item

    def _raw_text(self, asset):
        if asset.inline:
            return asset.inline
        try:
            return WebAsset._fetch_content(asset)
        except Exception as exc:  # noqa: BLE001
            return asset.generate_error(str(exc)) if hasattr(asset, "generate_error") else ""

    def _compare_with_python(self, kind, rust_content, rust_map):
        try:
            capture = CaptureBundle(
                self.name,
                self.files,
                self.external_assets,
                env=self.env,
                css=self.has_css,
                js=self.has_js,
                binary=self.has_binary,
                debug_assets=self.is_debug_assets,
                rtl=self.rtl,
                assets_params=self.assets_params,
                autoprefix=self.autoprefix,
            )
            if kind == "js":
                capture.js()
            else:
                capture.css()
            python_content = capture.captured.get(
                ("min." + kind) if not self.is_debug_assets else kind, ""
            )
            if python_content != rust_content:
                _logger.warning(
                    "rust_odoo_fast_assets: rust output differs from Python for bundle %s (%s); serving rust output",
                    self.name,
                    kind,
                )
            if self.is_debug_assets and rust_map is not None:
                python_map = capture.captured.get(f"{kind}.map")
                if python_map and python_map != rust_map:
                    _logger.warning(
                        "rust_odoo_fast_assets: rust output differs from Python for bundle %s (%s.map); serving rust output",
                        self.name,
                        kind,
                    )
        except Exception as exc:  # noqa: BLE001
            _logger.warning(
                "rust_odoo_fast_assets: could not compare rust output with Python for bundle %s: %s",
                self.name,
                exc,
            )

    def _rewrite_sourcemap_url(self, content, map_url):
        marker_js = "//# sourceMappingURL="
        marker_css = "/*# sourceMappingURL="
        if marker_js in content:
            head, _, _tail = content.rpartition(marker_js)
            return f"{head}{marker_js}{map_url}"
        if marker_css in content:
            head, _, _tail = content.rpartition(marker_css)
            return f"{head}{marker_css}{map_url} */"
        return content

    def _css_with_errors(self, extension, error_message):
        error_message = error_message.replace('"', r"\"").replace("\n", r"\A").replace("*", r"\*")
        previous_attachment = self.get_attachments(extension, ignore_version=True)
        previous_css = previous_attachment.raw.decode() if previous_attachment else ""
        css_error_message_header = "\n\n/* ## CSS error message ##*/"
        previous_css = previous_css.split(css_error_message_header)[0]
        return css_error_message_header.join([
            previous_css,
            """
body::before {
  font-weight: bold;
  content: "A css error occurred, using an old style to render this page";
  position: fixed;
  left: 0;
  bottom: 0;
  z-index: 100000000000;
  background-color: #C00;
  color: #DDD;
}

css_error_message {
  content: "%s";
}
""" % error_message,
        ])

    def _log_missing(self, status):
        if status["reason"] == "missing":
            _logger.warning(
                "rust_odoo_fast_assets: no executable for architecture %s; falling back to Python asset build",
                status["arch"],
            )
        else:
            _logger.warning(
                "rust_odoo_fast_assets: executable %s cannot run in this environment; falling back to Python asset build",
                status["path"],
            )

    def _fallback_enabled(self):
        param = self.env["ir.config_parameter"].sudo().get_str("rust_odoo_fast_assets.fallback_on_crash")
        if param in ("True", "true", "1"):
            return True
        if param in ("False", "false", "0"):
            return False
        return not self.is_debug_assets

    def _run_python_fallback(self, fallback):
        previous = self._python_fallback
        self._python_fallback = True
        try:
            return fallback()
        finally:
            self._python_fallback = previous

    def _handle_crash(self, exc, fallback):
        _logger.warning(
            "rust_odoo_fast_assets: rust build failed for bundle %s: %s",
            self.name,
            exc,
        )
        if self._fallback_enabled():
            return self._run_python_fallback(fallback)
        raise


ANY_PLACEHOLDER = "_______"
