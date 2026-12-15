# Regenerates assets/icon.ico from assets/icon.png for the `cargo run` desktop host,
# which needs a real .ico (Windows LoadImageW with IMAGE_ICON). `nsh package` builds
# its own icon resources from the PNG, so this file is only used by the dev path.
# Run from the assets directory: powershell -ExecutionPolicy Bypass -File make-ico.ps1
$ErrorActionPreference = 'Stop'

Add-Type -Language CSharp -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;

public static class IconBuilder
{
    static readonly int[] Sizes = { 16, 24, 32, 48, 64, 128, 256 };

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr LoadImageW(IntPtr hInst, string name, int type, int cx, int cy, uint fuLoad);

    [DllImport("user32.dll")]
    static extern int GetSystemMetrics(int index);

    public static string Build(string pngPath, string icoPath)
    {
        var images = new List<byte[]>();
        using (var source = new Bitmap(pngPath))
        {
            foreach (int size in Sizes) images.Add(Render(size, source));
        }

        using (var file = File.Create(icoPath))
        using (var w = new BinaryWriter(file))
        {
            w.Write((ushort)0);
            w.Write((ushort)1);
            w.Write((ushort)images.Count);
            uint offset = (uint)(6 + 16 * images.Count);
            for (int i = 0; i < images.Count; i++)
            {
                int size = Sizes[i];
                byte side = size >= 256 ? (byte)0 : (byte)size;
                w.Write(side);
                w.Write(side);
                w.Write((byte)0);
                w.Write((byte)0);
                w.Write((ushort)1);
                w.Write((ushort)32);
                w.Write((uint)images[i].Length);
                w.Write(offset);
                offset += (uint)images[i].Length;
            }
            foreach (var image in images) w.Write(image);
        }

        // Prove the exact call nsh makes succeeds at the title bar and taskbar sizes.
        int small = GetSystemMetrics(49);   // SM_CXSMICON
        int big = GetSystemMetrics(11);     // SM_CXICON
        var loaded = new List<string>();
        foreach (int side in new[] { small, big })
        {
            IntPtr handle = LoadImageW(IntPtr.Zero, icoPath, 3 /* IMAGE_ICON */, side, side, 0x0010 /* LR_LOADFROMFILE */);
            loaded.Add(side + "px=" + (handle == IntPtr.Zero ? "FAILED " + Marshal.GetLastWin32Error() : "ok"));
        }
        return images.Count + " sizes, " + new FileInfo(icoPath).Length + " bytes; LoadImageW " + string.Join(", ", loaded);
    }

    static byte[] Render(int size, Bitmap source)
    {
        using (var bmp = new Bitmap(size, size, PixelFormat.Format32bppArgb))
        {
            using (var g = Graphics.FromImage(bmp))
            {
                g.Clear(Color.Transparent);
                g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                g.SmoothingMode = SmoothingMode.HighQuality;
                g.DrawImage(source, new Rectangle(0, 0, size, size));
            }

            int stride;
            byte[] pixels;
            BitmapData data = bmp.LockBits(new Rectangle(0, 0, size, size), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            try
            {
                stride = data.Stride;
                pixels = new byte[stride * size];
                Marshal.Copy(data.Scan0, pixels, 0, pixels.Length);
            }
            finally
            {
                bmp.UnlockBits(data);
            }

            int xorSize = size * size * 4;
            int andRow = ((size + 31) / 32) * 4;
            byte[] outBuf = new byte[40 + xorSize + andRow * size];

            Write32(outBuf, 0, 40);
            Write32(outBuf, 4, size);
            Write32(outBuf, 8, size * 2);           // XOR image plus AND mask
            outBuf[12] = 1;                          // planes
            outBuf[14] = 32;                         // bit count
            Write32(outBuf, 20, xorSize);

            for (int y = 0; y < size; y++)           // bottom-up
            {
                Array.Copy(pixels, (size - 1 - y) * stride, outBuf, 40 + y * size * 4, size * 4);
            }
            return outBuf;                           // AND mask stays zero: fully opaque alpha
        }
    }

    static void Write32(byte[] b, int at, int value)
    {
        b[at] = (byte)value;
        b[at + 1] = (byte)(value >> 8);
        b[at + 2] = (byte)(value >> 16);
        b[at + 3] = (byte)(value >> 24);
    }
}
'@

$assets = Split-Path -Parent $MyInvocation.MyCommand.Path
[IconBuilder]::Build((Join-Path $assets 'icon.png'), (Join-Path $assets 'icon.ico'))
