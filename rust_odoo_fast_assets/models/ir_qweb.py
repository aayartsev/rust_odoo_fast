from odoo import models

from ..bundle import RustAssetsBundle
from ..hooks import check_binary


class IrQWeb(models.AbstractModel):
    _inherit = "ir.qweb"

    def _register_hook(self):
        super()._register_hook()
        check_binary(self.env)

    def _get_asset_bundle(
        self,
        bundle_name,
        css=True,
        js=True,
        binary=False,
        debug_assets=False,
        rtl=False,
        assets_params=None,
        autoprefix=False,
    ):
        if assets_params is None:
            assets_params = self.env["ir.asset"]._get_asset_params()
        files, external_assets = self._get_asset_content(bundle_name, assets_params)
        return RustAssetsBundle(
            bundle_name,
            files,
            external_assets,
            env=self.env,
            css=css,
            js=js,
            binary=binary,
            debug_assets=debug_assets,
            rtl=rtl,
            assets_params=assets_params,
            autoprefix=autoprefix,
        )
