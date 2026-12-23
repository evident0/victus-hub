// SPDX-License-Identifier: GPL-2.0-or-later
/*
 * hp-kbd-rgb - HP Omen/Victus keyboard RGB companion driver.
 *
 * This is an out-of-tree companion module based on the upstream hp-wmi
 * multicolor keyboard backlight patch series.  It does not claim the HP WMI
 * GUID, so the stock hp-wmi driver can remain loaded for hotkeys, fan hwmon,
 * platform profiles, and rfkill.
 */

#define pr_fmt(fmt) KBUILD_MODNAME ": " fmt

#include <linux/acpi.h>
#include <linux/errno.h>
#include <linux/init.h>
#include <linux/kernel.h>
#include <linux/led-class-multicolor.h>
#include <linux/leds.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/platform_device.h>
#include <linux/slab.h>
#include <linux/string.h>
#include <linux/timekeeping.h>
#include <linux/types.h>
#include <linux/wmi.h>

MODULE_AUTHOR("Evident / upstream hp-wmi RGB patch authors");
MODULE_DESCRIPTION("HP Omen/Victus keyboard RGB companion driver");
MODULE_LICENSE("GPL");

#define HPWMI_BIOS_GUID "5FB7F034-2C63-45E9-BE91-3D44E2C707E4"
#define HP_COLOR_TABLE_SIZE 128
#define HP_COLOR_TABLE_PADDING 25
#define HP_MAX_KBD_ZONES 4
#define HP_COLOR_TABLE_ZONE_SLOTS 8

#define HPWMI_BACKLIGHT_SET_OFF_QUERY 0x64
#define HPWMI_BACKLIGHT_SET_ON_QUERY 0xE4
#define HPWMI_HARDWARE_QUERY 0x04
#define HPWMI_RET_INVALID_PARAMETERS 0x05

/*
 * Effects repaint many times a second. Reuse the last colour table that long
 * instead of reading it back for every write. Boot time also counts suspend,
 * so a resume always starts from a fresh read.
 */
#define HP_COLOR_TABLE_MAX_AGE_SECS 5


enum hp_keyboard_type {
	HP_KEYBOARD_TYPE_STANDARD = 0x0,
	HP_KEYBOARD_TYPE_FOURZONE_WITH_NUMPAD = 0x1,
	HP_KEYBOARD_TYPE_FOURZONE_WITHOUT_NUMPAD = 0x2,
	HP_KEYBOARD_TYPE_RGB_PER_KEY = 0x3,
	HP_KEYBOARD_TYPE_SINGLEZONE_WITH_NUMPAD = 0x4,
	HP_KEYBOARD_TYPE_SINGLEZONE_WITHOUT_NUMPAD = 0x5,
};

enum hp_wmi_gm_commandtype {
	HPWMI_GET_KEYBOARD_TYPE_QUERY = 0x2b,
};

enum hp_wmi_backlight_commandtype {
	HPWMI_BACKLIGHT_SUPPORT_QUERY = 0x01,
	HPWMI_BACKLIGHT_COLOR_GET_QUERY = 0x02,
	HPWMI_BACKLIGHT_COLOR_SET_QUERY = 0x03,
	HPWMI_BACKLIGHT_BRIGHTNESS_GET_QUERY = 0x04,
	HPWMI_BACKLIGHT_BRIGHTNESS_SET_QUERY = 0x05,
};

enum hp_wmi_command {
	HPWMI_READ = 0x01,
	HPWMI_WRITE = 0x02,
	HPWMI_GM = 0x20008,
	HPWMI_BACKLIGHT = 0x20009,
};

struct bios_args {
	u32 signature;
	u32 command;
	u32 commandtype;
	u32 datasize;
	u8 data[];
};

struct bios_return {
	u32 sigpass;
	u32 return_code;
};

struct hp_kbd_led_priv {
	unsigned int zone;
	enum led_brightness last_brightness;
	bool brightness_known;
};

struct hp_kbd_rgb_state {
	struct led_classdev_mc leds[HP_MAX_KBD_ZONES];
	struct hp_kbd_led_priv priv[HP_MAX_KBD_ZONES];
	struct mc_subled subleds[HP_MAX_KBD_ZONES][3];
	u8 keyboard_type;
	unsigned int zone_count;
	struct led_classdev white;
};

static DEFINE_MUTEX(hp_kbd_wmi_mutex);
/* Protects the LED state and the cached colour table. */
static DEFINE_MUTEX(hp_kbd_state_lock);
static u8 cached_table[HP_COLOR_TABLE_SIZE];
static bool cached_table_valid;
static time64_t cached_table_at;
static bool zero_insize_support;
static bool zero_insize;
module_param(zero_insize, bool, 0444);
MODULE_PARM_DESC(zero_insize, "Force zero input size for WMI read queries");

static struct platform_device *hp_kbd_rgb_pdev;
static struct hp_kbd_rgb_state hp_kbd_rgb;

static const char * const hp_zone_names_4[HP_MAX_KBD_ZONES] = {
	[0] = "zoned_backlight-right",
	[1] = "zoned_backlight-center",
	[2] = "zoned_backlight-left",
	[3] = "zoned_backlight-wasd",
};

static int encode_outsize_for_pvsz(int outsize)
{
	if (outsize > 4096)
		return -EINVAL;
	if (outsize > 1024)
		return 5;
	if (outsize > 128)
		return 4;
	if (outsize > 4)
		return 3;
	if (outsize > 0)
		return 2;
	return 1;
}

static int hp_wmi_perform_query(int query, enum hp_wmi_command command,
					void *buffer, int insize, int outsize)
{
	struct acpi_buffer input, output = { ACPI_ALLOCATE_BUFFER, NULL };
	struct bios_return *bios_return;
	union acpi_object *obj = NULL;
	struct bios_args *args = NULL;
	int mid, actual_insize, actual_outsize;
	size_t bios_args_size;
	int ret;

	mid = encode_outsize_for_pvsz(outsize);
	if (mid < 0)
		return mid;

	actual_insize = max(insize, 128);
	bios_args_size = struct_size(args, data, actual_insize);
	args = kzalloc(bios_args_size, GFP_KERNEL);
	if (!args)
		return -ENOMEM;

	input.length = bios_args_size;
	input.pointer = args;
	args->signature = 0x55434553;
	args->command = command;
	args->commandtype = query;
	args->datasize = insize;
	if (insize > 0)
		memcpy(args->data, buffer, flex_array_size(args, data, insize));

	mutex_lock(&hp_kbd_wmi_mutex);
	ret = wmi_evaluate_method(HPWMI_BIOS_GUID, 0, mid, &input, &output);
	mutex_unlock(&hp_kbd_wmi_mutex);
	if (ret)
		goto out_free;

	obj = output.pointer;
	if (!obj || obj->type != ACPI_TYPE_BUFFER || !obj->buffer.pointer ||
	    obj->buffer.length < sizeof(*bios_return)) {
		ret = -EINVAL;
		goto out_free;
	}

	bios_return = (struct bios_return *)obj->buffer.pointer;
	ret = bios_return->return_code;
	if (ret || !outsize)
		goto out_free;

	actual_outsize = min(outsize,
			     (int)(obj->buffer.length - sizeof(*bios_return)));
	memcpy(buffer, obj->buffer.pointer + sizeof(*bios_return), actual_outsize);
	memset(buffer + actual_outsize, 0, outsize - actual_outsize);

out_free:
	kfree(obj);
	kfree(args);
	return ret;
}

static int hp_kbd_backlight_get_color_table(u8 color_table[HP_COLOR_TABLE_SIZE])
{
	int insize = (zero_insize || zero_insize_support) ? 0 : HP_COLOR_TABLE_SIZE;

	memset(color_table, 0, HP_COLOR_TABLE_SIZE);
	return hp_wmi_perform_query(HPWMI_BACKLIGHT_COLOR_GET_QUERY,
				     HPWMI_BACKLIGHT, color_table,
				     insize, HP_COLOR_TABLE_SIZE);
}

/* Write every zone's current colour, if the firmware does not have it yet. */
static int hp_kbd_backlight_paint(void)
{
	u8 color_table[HP_COLOR_TABLE_SIZE], sent[HP_COLOR_TABLE_SIZE];
	time64_t now = ktime_get_boottime_seconds();
	int slots = hp_kbd_rgb.zone_count == 1 ? HP_COLOR_TABLE_ZONE_SLOTS :
						 hp_kbd_rgb.zone_count;
	int ret, slot, i;

	if (!cached_table_valid ||
	    now - cached_table_at >= HP_COLOR_TABLE_MAX_AGE_SECS) {
		cached_table_valid = false;
		ret = hp_kbd_backlight_get_color_table(cached_table);
		if (ret)
			return ret < 0 ? ret : -EINVAL;
		cached_table_valid = true;
		cached_table_at = now;
	}

	memcpy(color_table, cached_table, sizeof(color_table));
	for (slot = 0; slot < slots; slot++) {
		struct mc_subled *color =
			hp_kbd_rgb.subleds[hp_kbd_rgb.zone_count == 1 ? 0 : slot];

		for (i = 0; i < 3; i++)
			color_table[HP_COLOR_TABLE_PADDING + slot * 3 + i] =
				color[i].brightness;
	}
	if (!memcmp(color_table, cached_table, sizeof(color_table)))
		return 0;

	/* The query overwrites its buffer with the reply. */
	memcpy(sent, color_table, sizeof(sent));
	ret = hp_wmi_perform_query(HPWMI_BACKLIGHT_COLOR_SET_QUERY,
				     HPWMI_BACKLIGHT, color_table,
				     HP_COLOR_TABLE_SIZE, HP_COLOR_TABLE_SIZE);
	if (ret) {
		cached_table_valid = false;
		return ret < 0 ? ret : -EINVAL;
	}
	memcpy(cached_table, sent, sizeof(sent));

	return 0;
}

/* 1 or 0, or a negative error when the firmware does not answer. */
static int hp_kbd_backlight_state(void)
{
	u8 data = 0;
	int ret;

	ret = hp_wmi_perform_query(HPWMI_BACKLIGHT_BRIGHTNESS_GET_QUERY,
				     HPWMI_BACKLIGHT, &data,
				     sizeof(data), sizeof(data));
	if (ret)
		return ret < 0 ? ret : -EIO;

	/* Some keys step through levels in the low bits; bit 7 is on. */
	return !!(data & 0x80);
}

static bool hp_kbd_backlight_is_on(void)
{
	return hp_kbd_backlight_state() > 0;
}

static int hp_kbd_backlight_set_on(bool on)
{
	u8 data = on ? HPWMI_BACKLIGHT_SET_ON_QUERY : HPWMI_BACKLIGHT_SET_OFF_QUERY;
	int ret;

	ret = hp_wmi_perform_query(HPWMI_BACKLIGHT_BRIGHTNESS_SET_QUERY,
				     HPWMI_BACKLIGHT, &data,
				     sizeof(data), sizeof(data));
	if (ret < 0)
		return ret;
	if (ret)
		return -EINVAL;

	return 0;
}

static struct hp_kbd_led_priv *hp_led_get_priv(struct led_classdev *led_cdev)
{
	struct led_classdev_mc *mc_cdev = lcdev_to_mccdev(led_cdev);
	int zone = mc_cdev - hp_kbd_rgb.leds;

	return &hp_kbd_rgb.priv[zone];
}

static int hp_kbd_set_brightness(struct led_classdev *led_cdev,
				 enum led_brightness brightness)
{
	struct hp_kbd_led_priv *priv = hp_led_get_priv(led_cdev);
	struct led_classdev_mc *mc_cdev = lcdev_to_mccdev(led_cdev);
	bool level_changed;
	int ret;

	guard(mutex)(&hp_kbd_state_lock);

	led_mc_calc_color_components(mc_cdev, brightness);

	/*
	 * A colour write arrives here with the brightness unchanged. Only a new
	 * level needs the backlight state, which costs a firmware call.
	 */
	level_changed = !priv->brightness_known ||
			priv->last_brightness != brightness;
	/* A dark zone has no colour to show, and a resume may repeat the level. */
	if (!level_changed && !brightness)
		return 0;
	if (level_changed && brightness && !hp_kbd_backlight_is_on()) {
		ret = hp_kbd_backlight_set_on(true);
		if (ret)
			return ret;
	}

	/* Turning the backlight on lights all zones, so paint them together. */
	ret = hp_kbd_backlight_paint();
	if (ret) {
		priv->brightness_known = false;
		return ret;
	}
	priv->last_brightness = brightness;
	priv->brightness_known = true;

	return 0;
}

static int hp_kbd_white_set_brightness(struct led_classdev *led_cdev,
				       enum led_brightness brightness)
{
	guard(mutex)(&hp_kbd_state_lock);

	return hp_kbd_backlight_set_on(brightness != LED_OFF);
}

static ssize_t keyboard_type_show(struct device *dev,
				  struct device_attribute *attr, char *buf)
{
	return sysfs_emit(buf, "0x%02x\n", hp_kbd_rgb.keyboard_type);
}
static DEVICE_ATTR_RO(keyboard_type);

/*
 * The backlight key is handled by the firmware, which tells nobody. Reading
 * this shows what it did. Writing 0 switches the whole backlight off in
 * firmware and keeps the colours, so the key can bring them back; a brightness
 * of 0 would paint them black. To switch on, write a brightness.
 */
static ssize_t backlight_on_show(struct device *dev,
				 struct device_attribute *attr, char *buf)
{
	int state;

	scoped_guard(mutex, &hp_kbd_state_lock)
		state = hp_kbd_backlight_state();
	if (state < 0)
		return state;

	return sysfs_emit(buf, "%d\n", state);
}

static int hp_kbd_backlight_off(void)
{
	int ret, i;

	guard(mutex)(&hp_kbd_state_lock);

	ret = hp_kbd_backlight_set_on(false);
	if (ret)
		return ret;
	/* Let the caller fall back to black where the command does nothing. */
	if (hp_kbd_backlight_state() > 0)
		return -EIO;

	for (i = 0; i < HP_MAX_KBD_ZONES; i++) {
		hp_kbd_rgb.leds[i].led_cdev.brightness = LED_OFF;
		hp_kbd_rgb.priv[i].last_brightness = LED_OFF;
		hp_kbd_rgb.priv[i].brightness_known = true;
	}
	hp_kbd_rgb.white.brightness = LED_OFF;

	return 0;
}

static ssize_t backlight_on_store(struct device *dev,
				  struct device_attribute *attr,
				  const char *buf, size_t count)
{
	bool on;
	int ret;

	ret = kstrtobool(buf, &on);
	if (ret)
		return ret;
	if (on)
		return -EINVAL;
	ret = hp_kbd_backlight_off();

	return ret ? ret : count;
}
/* Each read is a firmware call, so keep it to the daemon. */
static DEVICE_ATTR_ADMIN_RW(backlight_on);

static ssize_t zone_count_show(struct device *dev,
			       struct device_attribute *attr, char *buf)
{
	return sysfs_emit(buf, "%u\n", hp_kbd_rgb.zone_count);
}
static DEVICE_ATTR_RO(zone_count);

static ssize_t zero_insize_support_show(struct device *dev,
					struct device_attribute *attr, char *buf)
{
	return sysfs_emit(buf, "%d\n", zero_insize || zero_insize_support);
}
static DEVICE_ATTR_RO(zero_insize_support);

static struct attribute *hp_kbd_rgb_attrs[] = {
	&dev_attr_backlight_on.attr,
	&dev_attr_keyboard_type.attr,
	&dev_attr_zone_count.attr,
	&dev_attr_zero_insize_support.attr,
	NULL,
};
ATTRIBUTE_GROUPS(hp_kbd_rgb);

static int hp_kbd_rgb_register_zone(struct device *dev, unsigned int zone,
				    const u8 color_table[HP_COLOR_TABLE_SIZE])
{
	struct led_classdev_mc *mc_cdev = &hp_kbd_rgb.leds[zone];
	struct led_classdev *led_cdev = &mc_cdev->led_cdev;
	struct hp_kbd_led_priv *priv = &hp_kbd_rgb.priv[zone];
	struct mc_subled *subleds = hp_kbd_rgb.subleds[zone];
	int i, ret;

	if (hp_kbd_rgb.zone_count == 1)
		led_cdev->name = "hp::kbd_backlight";
	else
		led_cdev->name = devm_kasprintf(dev, GFP_KERNEL,
						 "hp::kbd_backlight_%s",
						 hp_zone_names_4[zone]);
	if (!led_cdev->name)
		return -ENOMEM;

	led_cdev->brightness = hp_kbd_backlight_is_on() ? LED_FULL : LED_OFF;
	led_cdev->max_brightness = LED_FULL;
	led_cdev->brightness_set_blocking = hp_kbd_set_brightness;
	led_cdev->flags = LED_CORE_SUSPENDRESUME | LED_RETAIN_AT_SHUTDOWN;

	subleds[0].color_index = LED_COLOR_ID_RED;
	subleds[1].color_index = LED_COLOR_ID_GREEN;
	subleds[2].color_index = LED_COLOR_ID_BLUE;

	for (i = 0; i < 3; i++) {
		int offset = HP_COLOR_TABLE_PADDING + zone * 3 + i;

		subleds[i].channel = zone * 3 + i;
		subleds[i].intensity = color_table[offset];
		subleds[i].brightness = color_table[offset];
	}

	mc_cdev->subled_info = subleds;
	mc_cdev->num_colors = 3;
	priv->zone = zone;

	ret = devm_led_classdev_multicolor_register(dev, mc_cdev);
	if (ret)
		return ret;

	return 0;
}

/*
 * Keyboard type 0 only means "standard layout": 8BA9 reports it and has four
 * colour zones, most others have a plain white backlight. Tell them apart by
 * the two answers no RGB board has ever given (from Ohman's owner reports).
 *
 * @support: first two bytes of the support query
 * @table: colour table, or NULL if the firmware refused it
 * @backlight: backlight byte, level in bits 0-6 and on in bit 7
 *
 * Returns the zone count, 0 for a white backlight, -ENODEV for none at all.
 */
static int hp_kbd_classify_standard(const u8 support[2], const u8 *table,
				    u8 backlight)
{
	bool black;

	if (!table)
		return backlight & 0x7f ? 0 : -ENODEV;

	black = !memchr_inv(table + HP_COLOR_TABLE_PADDING, 0,
			    HP_MAX_KBD_ZONES * 3);
	if (black && !backlight)
		return -ENODEV;
	if (support[0] == 0x06 ||
	    (support[0] == 0x01 && !support[1] && !table[0] && black))
		return 0;

	return HP_MAX_KBD_ZONES;
}

static int hp_kbd_probe_standard(bool type_known)
{
	u8 color_table[HP_COLOR_TABLE_SIZE], support[128] = { 0 }, backlight = 0;
	bool has_table;

	if (hp_wmi_perform_query(HPWMI_BACKLIGHT_BRIGHTNESS_GET_QUERY,
				 HPWMI_BACKLIGHT, &backlight,
				 sizeof(backlight), sizeof(backlight)))
		return -ENODEV;
	has_table = !hp_kbd_backlight_get_color_table(color_table);
	/* A refused type query says nothing about the layout. */
	if (!type_known)
		return has_table && backlight ? HP_MAX_KBD_ZONES : -ENODEV;
	if (hp_wmi_perform_query(HPWMI_BACKLIGHT_SUPPORT_QUERY, HPWMI_BACKLIGHT,
				 support, 0, sizeof(support)))
		memset(support, 0, sizeof(support));

	return hp_kbd_classify_standard(support, has_table ? color_table : NULL,
					backlight);
}

static int hp_kbd_register_white(struct device *dev)
{
	struct led_classdev *led_cdev = &hp_kbd_rgb.white;
	int ret;

	led_cdev->name = "hp::kbd_backlight";
	led_cdev->brightness = hp_kbd_backlight_is_on() ? LED_ON : LED_OFF;
	led_cdev->max_brightness = LED_ON;
	led_cdev->brightness_set_blocking = hp_kbd_white_set_brightness;
	led_cdev->flags = LED_CORE_SUSPENDRESUME | LED_RETAIN_AT_SHUTDOWN;

	ret = devm_led_classdev_register(dev, led_cdev);
	if (!ret)
		dev_info(dev, "registered white keyboard backlight\n");

	return ret;
}

static int hp_kbd_rgb_setup(struct device *dev)
{
	u8 color_table[HP_COLOR_TABLE_SIZE];
	u8 keyboard_type = 0;
	unsigned int zone_count;
	int ret;
	unsigned int zone;

	ret = hp_wmi_perform_query(HPWMI_GET_KEYBOARD_TYPE_QUERY, HPWMI_GM,
				     &keyboard_type, sizeof(keyboard_type),
				     sizeof(keyboard_type));
	if (ret < 0)
		return ret;
	if (ret || keyboard_type == 0xff)
		keyboard_type = HP_KEYBOARD_TYPE_STANDARD;

	switch (keyboard_type) {
	case HP_KEYBOARD_TYPE_FOURZONE_WITH_NUMPAD:
	case HP_KEYBOARD_TYPE_FOURZONE_WITHOUT_NUMPAD:
		zone_count = 4;
		break;
	case HP_KEYBOARD_TYPE_SINGLEZONE_WITH_NUMPAD:
	case HP_KEYBOARD_TYPE_SINGLEZONE_WITHOUT_NUMPAD:
		zone_count = 1;
		break;
	case HP_KEYBOARD_TYPE_RGB_PER_KEY:
		dev_info(dev, "per-key RGB keyboard reported; unsupported by this driver\n");
		return -EOPNOTSUPP;
	case HP_KEYBOARD_TYPE_STANDARD:
		ret = hp_kbd_probe_standard(!ret);
		if (ret < 0) {
			dev_info(dev, "keyboard has no controllable backlight\n");
			return ret;
		}
		if (!ret) {
			hp_kbd_rgb.keyboard_type = keyboard_type;
			hp_kbd_rgb.zone_count = 1;
			return hp_kbd_register_white(dev);
		}
		zone_count = ret;
		break;
	default:
		dev_info(dev, "unsupported keyboard type 0x%02x\n", keyboard_type);
		return -EOPNOTSUPP;
	}

	ret = hp_kbd_backlight_get_color_table(color_table);
	if (ret)
		return ret < 0 ? ret : -EIO;

	hp_kbd_rgb.keyboard_type = keyboard_type;
	hp_kbd_rgb.zone_count = zone_count;

	/* A paint for one zone covers all of them, registered or not. */
	for (zone = 0; zone < zone_count; zone++) {
		struct mc_subled *subleds = hp_kbd_rgb.subleds[zone];
		int i;

		for (i = 0; i < 3; i++)
			subleds[i].brightness =
				color_table[HP_COLOR_TABLE_PADDING + zone * 3 + i];
	}

	for (zone = 0; zone < zone_count; zone++) {
		ret = hp_kbd_rgb_register_zone(dev, zone, color_table);
		if (ret)
			return ret;
	}

	dev_info(dev, "registered keyboard RGB type 0x%02x with %u zone(s)\n",
		 keyboard_type, zone_count);
	return 0;
}

static int __init hp_kbd_rgb_init(void)
{
	int ret, tmp = 0;

	if (!wmi_has_guid(HPWMI_BIOS_GUID))
		return -ENODEV;

	hp_kbd_rgb_pdev = platform_device_register_simple("hp-kbd-rgb",
						       PLATFORM_DEVID_NONE, NULL, 0);
	if (IS_ERR(hp_kbd_rgb_pdev))
		return PTR_ERR(hp_kbd_rgb_pdev);

	if (hp_wmi_perform_query(HPWMI_HARDWARE_QUERY, HPWMI_READ, &tmp,
				 sizeof(tmp), sizeof(tmp)) ==
	    HPWMI_RET_INVALID_PARAMETERS)
		zero_insize_support = true;

	ret = sysfs_create_groups(&hp_kbd_rgb_pdev->dev.kobj, hp_kbd_rgb_groups);
	if (ret)
		goto err_unregister;

	ret = hp_kbd_rgb_setup(&hp_kbd_rgb_pdev->dev);
	if (ret)
		goto err_groups;

	return 0;

err_groups:
	sysfs_remove_groups(&hp_kbd_rgb_pdev->dev.kobj, hp_kbd_rgb_groups);
err_unregister:
	platform_device_unregister(hp_kbd_rgb_pdev);
	return ret;
}

static void __exit hp_kbd_rgb_exit(void)
{
	sysfs_remove_groups(&hp_kbd_rgb_pdev->dev.kobj, hp_kbd_rgb_groups);
	platform_device_unregister(hp_kbd_rgb_pdev);
}

module_init(hp_kbd_rgb_init);
module_exit(hp_kbd_rgb_exit);
