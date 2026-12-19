from odoo.addons.rust_odoo_fast_assets.hooks import check_binary, reset_asset_attachments


def migrate(cr, version):
    from odoo import api, SUPERUSER_ID

    env = api.Environment(cr, SUPERUSER_ID, {})
    check_binary(env)
    reset_asset_attachments(env)
