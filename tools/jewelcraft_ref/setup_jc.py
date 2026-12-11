import bpy, addon_utils, sys
bpy.ops.preferences.addon_enable(module="bl_ext.user_default.jewelcraft")
JC = sys.modules["bl_ext.user_default.jewelcraft"]
