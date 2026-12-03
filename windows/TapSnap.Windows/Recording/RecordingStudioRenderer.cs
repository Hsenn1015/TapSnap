using System;
using System.Runtime.InteropServices;
using SkiaSharp;

namespace TapSnap.Windows;

internal static class RecordingStudioRenderer
{
    /// <summary>
    /// 使用 SkiaSharp 将源帧 BGRA32 缓冲合成到目标成片画布（背景渐变/虚化 + 自动缩放 + 过渡动感模糊 + 圆角阴影）。
    /// </summary>
    public static void RenderFrame(
        byte[] sourceBgra,
        int sourceWidth,
        int sourceHeight,
        int sourceStride,
        double timeSeconds,
        RecordingStudioSettings settings,
        byte[] destBgra,
        int destWidth,
        int destHeight,
        int destStride)
    {
        var srcInfo = new SKImageInfo(sourceWidth, sourceHeight, SKColorType.Bgra8888, SKAlphaType.Premul);
        var dstInfo = new SKImageInfo(destWidth, destHeight, SKColorType.Bgra8888, SKAlphaType.Premul);

        var srcHandle = GCHandle.Alloc(sourceBgra, GCHandleType.Pinned);
        var dstHandle = GCHandle.Alloc(destBgra, GCHandleType.Pinned);
        try
        {
            using var srcImage = SKImage.FromPixels(srcInfo, srcHandle.AddrOfPinnedObject(), sourceStride);
            using var surface = SKSurface.Create(dstInfo, dstHandle.AddrOfPinnedObject(), destStride);
            if (srcImage == null || surface == null) return;

            var canvas = surface.Canvas;
            canvas.Clear(SKColors.Black);

            // 1. 绘制背景材质
            DrawBackdrop(canvas, srcImage, settings.Backdrop, destWidth, destHeight);

            // 2. 计算缩放裁切区域与可选动态模糊
            var camera = RecordingStudioMath.EvaluateCamera(
                timeSeconds, settings.Segments, settings.AutoZoomEnabled, settings.ZoomEasing);
            SKRect srcCrop = ComputeCropRect(sourceWidth, sourceHeight, camera);

            // 3. 计算视频卡片位置与圆角
            var (cx, cy, cw, ch) = RecordingStudioMath.CardRect(sourceWidth, sourceHeight, destWidth, destHeight, settings.Padding);
            var cardRect = new SKRect((float)cx, (float)cy, (float)(cx + cw), (float)(cy + ch));
            float shortEdge = Math.Min(destWidth, destHeight);
            float radius = (float)(settings.CornerRadius * shortEdge / 720.0);
            radius = Math.Min(radius, Math.Min(cardRect.Width, cardRect.Height) / 2f);
            using var roundCard = new SKRoundRect(cardRect, radius, radius);

            // 4. 卡片投影
            if (settings.ShadowIntensity > 0.01 && settings.Padding > 0.001)
            {
                float sigma = (float)((10 + settings.ShadowIntensity * 22) * shortEdge / 720.0);
                float dy = (float)((5 + settings.ShadowIntensity * 12) * shortEdge / 720.0);
                byte alpha = (byte)Math.Clamp((int)Math.Round((0.24 + settings.ShadowIntensity * 0.36) * 255), 0, 255);
                using var shadowPaint = new SKPaint
                {
                    IsAntialias = true,
                    Color = new SKColor(8, 13, 30, 255),
                    ImageFilter = SKImageFilter.CreateDropShadowOnly(0, dy, sigma, sigma, new SKColor(6, 10, 24, alpha))
                };
                canvas.DrawRoundRect(roundCard, shadowPaint);
            }

            // 5. 圆角裁切并绘制缩放画面
            canvas.Save();
            canvas.ClipRoundRect(roundCard, SKClipOperation.Intersect, true);
            using (var framePaint = new SKPaint { IsAntialias = true })
            {
                if (settings.MotionBlurEnabled && camera.Velocity > 0.25)
                {
                    float blurSigma = (float)Math.Min(4.5, (camera.Velocity - 0.25) * 1.4);
                    framePaint.ImageFilter = SKImageFilter.CreateBlur(blurSigma, blurSigma);
                }
                canvas.DrawImage(srcImage, srcCrop, cardRect, new SKSamplingOptions(SKFilterMode.Linear, SKMipmapMode.Linear), framePaint);
            }
            canvas.Restore();

            // 6. 细微高光描边
            if (settings.Padding > 0.001)
            {
                using var borderPaint = new SKPaint
                {
                    IsAntialias = true,
                    Style = SKPaintStyle.Stroke,
                    StrokeWidth = Math.Max(1f, shortEdge / 720f),
                    Color = settings.Backdrop == RecordingStudioBackdrop.Paper
                        ? new SKColor(15, 23, 42, 32)
                        : new SKColor(255, 255, 255, 58)
                };
                canvas.DrawRoundRect(roundCard, borderPaint);
            }
        }
        finally
        {
            dstHandle.Free();
            srcHandle.Free();
        }
    }

    private static void DrawBackdrop(SKCanvas canvas, SKImage source, RecordingStudioBackdrop backdrop, int width, int height)
    {
        var full = new SKRect(0, 0, width, height);
        if (backdrop == RecordingStudioBackdrop.BlurSelf)
        {
            float scale = Math.Max(width / (float)Math.Max(1, source.Width), height / (float)Math.Max(1, source.Height));
            float drawW = source.Width * scale;
            float drawH = source.Height * scale;
            var drawRect = new SKRect((width - drawW) / 2f, (height - drawH) / 2f, (width + drawW) / 2f, (height + drawH) / 2f);
            float sigma = Math.Max(14f, Math.Min(width, height) * 0.035f);
            using var blurPaint = new SKPaint
            {
                IsAntialias = true,
                ImageFilter = SKImageFilter.CreateBlur(sigma, sigma)
            };
            canvas.DrawImage(source, drawRect, new SKSamplingOptions(SKFilterMode.Linear), blurPaint);
            using var dimPaint = new SKPaint { Color = new SKColor(10, 15, 30, 66) };
            canvas.DrawRect(full, dimPaint);
            return;
        }

        uint[] rgb = RecordingStudioMath.BackdropGradientRgb(backdrop);
        var colors = new SKColor[rgb.Length];
        for (int i = 0; i < rgb.Length; i++)
        {
            colors[i] = new SKColor(
                (byte)((rgb[i] >> 16) & 0xFF),
                (byte)((rgb[i] >> 8) & 0xFF),
                (byte)(rgb[i] & 0xFF),
                255);
        }
        using var shader = SKShader.CreateLinearGradient(
            new SKPoint(0, 0),
            new SKPoint(width, height),
            colors,
            [0f, 0.52f, 1f],
            SKShaderTileMode.Clamp);
        using var paint = new SKPaint { Shader = shader };
        canvas.DrawRect(full, paint);
    }

    private static SKRect ComputeCropRect(int sourceWidth, int sourceHeight, RecordingStudioCameraState camera)
    {
        if (camera.Scale <= 1.002)
            return new SKRect(0, 0, sourceWidth, sourceHeight);

        double cropW = Math.Max(2, sourceWidth / camera.Scale);
        double cropH = Math.Max(2, sourceHeight / camera.Scale);
        double cx = camera.FocusX * sourceWidth;
        double cy = camera.FocusY * sourceHeight;
        double left = Math.Clamp(cx - cropW / 2.0, 0, Math.Max(0, sourceWidth - cropW));
        double top = Math.Clamp(cy - cropH / 2.0, 0, Math.Max(0, sourceHeight - cropH));
        return new SKRect((float)left, (float)top, (float)(left + cropW), (float)(top + cropH));
    }
}
