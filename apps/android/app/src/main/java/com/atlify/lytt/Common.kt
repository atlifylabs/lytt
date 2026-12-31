package com.atlify.lytt

import android.content.Context
import android.media.AudioAttributes
import android.os.VibrationEffect
import android.os.VibratorManager
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import com.atlify.eink.ui.LocalEinkPalette
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.mudita.mmd.components.buttons.ButtonMMD
import com.mudita.mmd.components.buttons.OutlinedButtonMMD
import com.mudita.mmd.components.nav_bar.NavigationBarDefaultsMMD
import com.mudita.mmd.components.switcher.SwitchMMD
import com.mudita.mmd.components.text.TextMMD
import com.mudita.mmd.components.top_app_bar.TopAppBarMMD

/** False while the app is in the background, so nothing ticks or redraws off-screen. */
val LocalResumed = compositionLocalOf { true }

val RowHeight = 72.dp
val Gutter = 16.dp
val ActionTileWidth = 56.dp
val ActionTileHeight = 48.dp

/** Crisp tactile buzz tuned for the Kompakt's on/off ERM motor (API 31 safe). */
@Suppress("DEPRECATION")
fun hapticBuzz(context: Context, durationMs: Long = 80L) {
    try {
        val vm = context.getSystemService(VibratorManager::class.java) ?: return
        val vibrator = vm.defaultVibrator
        if (!vibrator.hasVibrator()) return
        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        vibrator.vibrate(
            VibrationEffect.createOneShot(durationMs, VibrationEffect.DEFAULT_AMPLITUDE),
            attrs,
        )
    } catch (_: Exception) {
    }
}

/**
 * Text where every digit sits in a fixed-width cell. Digits never jitter sideways as a
 * timer ticks, so only the pixels of the digit that changed need to flip on e-ink.
 */
@Composable
fun FixedDigits(
    text: String,
    size: TextUnit,
    modifier: Modifier = Modifier,
    weight: FontWeight = FontWeight.Medium,
) {
    val density = LocalDensity.current
    val digit = with(density) { (size * 0.60f).toDp() }
    val separator = with(density) { (size * 0.30f).toDp() }
    Row(
        modifier,
        horizontalArrangement = Arrangement.Start,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        text.forEach { c ->
            Box(
                Modifier.width(if (c.isDigit()) digit else separator),
                contentAlignment = Alignment.Center,
            ) {
                TextMMD(c.toString(), fontSize = size, fontWeight = weight, maxLines = 1, softWrap = false)
            }
        }
    }
}

/** Mudita's signature 1px dotted list divider (2px dot, 2px gap), matching stock Kompakt apps. */
@Composable
fun DottedDivider(modifier: Modifier = Modifier, inset: Dp = Gutter) {
    val ink = LocalEinkPalette.current.ink
    Canvas(
        modifier
            .fillMaxWidth()
            .height(1.dp)
            .padding(horizontal = inset),
    ) {
        drawLine(
            color = ink,
            start = Offset(0f, size.height / 2f),
            end = Offset(size.width, size.height / 2f),
            strokeWidth = 1f,
            pathEffect = PathEffect.dashPathEffect(floatArrayOf(2f, 2f)),
        )
    }
}

/** Crisp 2px (~1.5dp) structural divider for top bars, mini-player, and bottom navigation. */
@Composable
fun SolidRule(modifier: Modifier = Modifier) {
    val ink = LocalEinkPalette.current.ink
    Canvas(modifier.fillMaxWidth().height(1.5.dp)) {
        drawLine(
            color = ink,
            start = Offset(0f, size.height / 2f),
            end = Offset(size.width, size.height / 2f),
            strokeWidth = 2f,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AppBar(
    title: String,
    onBack: (() -> Unit)? = null,
    showRule: Boolean = true,
    actions: @Composable () -> Unit = {},
) {
    val palette = LocalEinkPalette.current
    Column(Modifier.fillMaxWidth().background(palette.canvas)) {
        TopAppBarMMD(
            title = {
                TextMMD(
                    title,
                    style = MaterialTheme.typography.titleLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            navigationIcon = {
                if (onBack != null) {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back", tint = palette.ink)
                    }
                }
            },
            actions = { actions() },
            showDivider = false,
        )
        if (showRule) SolidRule()
    }
}

/** Pure-monochrome bottom nav bar with a bold selected label and a thicker 6dp (8px) underline. */
@Composable
fun BottomNavBar(content: @Composable RowScope.() -> Unit) {
    val palette = LocalEinkPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.canvas)
            .windowInsetsPadding(NavigationBarDefaultsMMD.windowInsets)
            .height(80.dp),
        verticalAlignment = Alignment.Bottom,
        content = content,
    )
}

@Composable
fun RowScope.BottomNavItem(
    selected: Boolean,
    onClick: () -> Unit,
    icon: ImageVector,
    label: String,
) {
    val palette = LocalEinkPalette.current
    Box(
        modifier = Modifier
            .weight(1f)
            .fillMaxHeight()
            .selectable(
                selected = selected,
                onClick = onClick,
                role = Role.Tab,
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
            ),
    ) {
        Column(
            modifier = Modifier
                .align(Alignment.Center)
                .padding(bottom = 4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(24.dp),
                tint = palette.ink,
            )
            Spacer(Modifier.height(6.dp))
            TextMMD(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = if (selected) FontWeight.Bold else FontWeight.Normal,
                color = palette.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (selected) {
            Box(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .height(6.dp)
                    .background(palette.ink),
            )
        }
    }
}

/** A filled ink button when selected, a crisp outlined button otherwise. */
@Composable
fun ChoiceButton(
    text: String,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val palette = LocalEinkPalette.current
    val padding = PaddingValues(horizontal = 4.dp)
    if (selected) {
        ButtonMMD(onClick, modifier.height(48.dp), contentPadding = padding) {
            TextMMD(text, style = MaterialTheme.typography.bodyMedium, maxLines = 1)
        }
    } else {
        OutlinedButtonMMD(
            onClick = onClick,
            modifier = modifier.height(48.dp),
            border = BorderStroke(1.5.dp, palette.ink),
            contentPadding = padding,
        ) {
            TextMMD(text, style = MaterialTheme.typography.bodyMedium, maxLines = 1)
        }
    }
}

/** Uniform 56x48dp monochrome icon toggle: solid ink fill when active, canvas with border when inactive. */
@Composable
fun IconToggleButton(
    icon: ImageVector,
    contentDescription: String,
    active: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = LocalEinkPalette.current
    Box(
        modifier = modifier
            .width(ActionTileWidth)
            .height(ActionTileHeight)
            .background(if (active) palette.ink else palette.canvas, RoundedCornerShape(8.dp))
            .border(BorderStroke(1.5.dp, palette.ink), RoundedCornerShape(8.dp))
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = if (active) palette.canvas else palette.ink,
            modifier = Modifier.size(24.dp),
        )
    }
}

@Composable
fun PrimaryButton(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    ButtonMMD(onClick, modifier.height(52.dp), enabled) {
        TextMMD(text, style = MaterialTheme.typography.titleMedium, maxLines = 1)
    }
}

@Composable
fun SecondaryButton(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val palette = LocalEinkPalette.current
    OutlinedButtonMMD(
        onClick = onClick,
        modifier = modifier.height(52.dp),
        enabled = enabled,
        border = BorderStroke(1.5.dp, palette.ink),
    ) {
        TextMMD(text, style = MaterialTheme.typography.titleMedium, maxLines = 1)
    }
}

@Composable
fun EmptyNote(
    text: String,
    modifier: Modifier = Modifier,
    action: String? = null,
    onAction: () -> Unit = {},
) {
    val palette = LocalEinkPalette.current
    Column(
        modifier.fillMaxSize().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        TextMMD(
            text,
            Modifier.fillMaxWidth(),
            textAlign = TextAlign.Center,
            style = MaterialTheme.typography.bodyMedium,
        )
        if (action != null) {
            Spacer(Modifier.height(16.dp))
            OutlinedButtonMMD(
                onClick = onAction,
                modifier = Modifier.fillMaxWidth().height(52.dp),
                border = BorderStroke(1.5.dp, palette.ink),
            ) {
                TextMMD(action, style = MaterialTheme.typography.titleMedium, maxLines = 1)
            }
        }
    }
}

/** High-contrast monochrome QR code with a permanent white quiet zone for reliable camera scanning. */
@Composable
fun QrCodeView(content: String, size: Dp = 210.dp) {
    val bmp = remember(content) {
        val hints = mapOf(EncodeHintType.MARGIN to 2)
        val matrix = QRCodeWriter().encode(content, BarcodeFormat.QR_CODE, 420, 420, hints)
        val w = matrix.width
        val h = matrix.height
        val pixels = IntArray(w * h)
        for (y in 0 until h) {
            val offset = y * w
            for (x in 0 until w) {
                pixels[offset + x] = if (matrix.get(x, y)) android.graphics.Color.BLACK else android.graphics.Color.WHITE
            }
        }
        android.graphics.Bitmap.createBitmap(pixels, w, h, android.graphics.Bitmap.Config.ARGB_8888)
            .asImageBitmap()
    }
    Box(
        modifier = Modifier
            .background(Color.White, RoundedCornerShape(8.dp))
            .border(BorderStroke(1.5.dp, LocalEinkPalette.current.ink), RoundedCornerShape(8.dp))
            .padding(10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Image(
            bitmap = bmp,
            contentDescription = "Pairing QR code",
            modifier = Modifier.size(size),
            filterQuality = FilterQuality.None,
        )
    }
}

@Composable
fun SettingsNavRow(
    title: String,
    detail: String? = null,
    onClick: () -> Unit,
) {
    val palette = LocalEinkPalette.current
    Column(Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 64.dp)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = onClick,
                )
                .padding(horizontal = Gutter, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                TextMMD(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Medium)
                if (!detail.isNullOrBlank()) {
                    TextMMD(detail, style = MaterialTheme.typography.bodySmall)
                }
            }
            Icon(
                imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                contentDescription = null,
                tint = palette.ink,
                modifier = Modifier.size(22.dp),
            )
        }
        DottedDivider()
    }
}

@Composable
fun SettingsSwitchRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 64.dp)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = { onCheckedChange(!checked) },
                )
                .padding(horizontal = Gutter, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextMMD(
                title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Medium,
                modifier = Modifier.weight(1f),
            )
            SwitchMMD(checked = checked, onCheckedChange = onCheckedChange)
        }
        DottedDivider()
    }
}
