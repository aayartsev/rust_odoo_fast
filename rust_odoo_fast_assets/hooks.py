import logging

from .rust_bridge import inspect_binary

_logger = logging.getLogger(__name__)


def check_binary(env=None):
    """Проверить, что бинарник модуля есть и запускается в текущем окружении."""
    status = inspect_binary()
    if status["ok"]:
        _logger.info(
            "rust_odoo_fast_assets: executable %s is ready for architecture %s",
            status["path"],
            status["arch"],
        )
        return status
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
    return status


def reset_asset_attachments(env):
    env["ir.attachment"].sudo().search([("url", "=like", "/web/assets/%")]).unlink()


def post_init_hook(env):
    check_binary(env)
    reset_asset_attachments(env)
