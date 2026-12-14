//! Sample / coefficient buffers (C: the `JSAMPARRAY` / `jvirt_barray_ptr` machinery of jmemmgr.c).
//!
//! C passes `JSAMPARRAY` = array of row pointers and re-points rows freely (jdmainct's wraparound pointers,
//! duplicated bottom rows, `input_data + k`). Here a [`SampArray`] owns the bytes and a *pointer list*
//! (`ptrs`, byte offsets of each row start); a [`RowView`] is `(data, stride, ptrs, origin)` and addresses rows by
//! signed index relative to `origin`, so negative indices (context rows) work like in C.
use crate::util::Block;

/// Owned 2-D sample storage (C: `alloc_sarray`) with an identity pointer list.
#[derive(Debug, Clone, Default)]
pub struct SampArray {
    pub data: Vec<u8>,
    pub stride: usize,
    /// Row start offsets into `data`; initially `[0, stride, 2*stride, ...]`.
    pub ptrs: Vec<usize>,
}

impl SampArray {
    /// C: `alloc_sarray(samplesperrow, numrows)` (rows are zero-filled; C leaves them uninitialised).
    pub fn new(samplesperrow: usize, numrows: usize) -> SampArray {
        SampArray {
            data: vec![0; samplesperrow * numrows],
            stride: samplesperrow,
            ptrs: (0..numrows).map(|r| r * samplesperrow).collect(),
        }
    }
    /// View with logical row 0 = pointer-list entry 0.
    pub fn view(&self) -> RowView<'_> {
        RowView {
            data: &self.data,
            stride: self.stride,
            ptrs: &self.ptrs,
            origin: 0,
        }
    }
    /// Mutable access to the row at pointer-list index `i`.
    pub fn row_mut(&mut self, i: usize) -> &mut [u8] {
        let off = self.ptrs[i];
        &mut self.data[off..off + self.stride]
    }
    pub fn row(&self, i: usize) -> &[u8] {
        let off = self.ptrs[i];
        &self.data[off..off + self.stride]
    }
}

/// Read-only `JSAMPARRAY` (C: pointer to an array of row pointers). `Copy`, so `input_data + k` is `view.offset(k)`.
#[derive(Debug, Clone, Copy)]
pub struct RowView<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub ptrs: &'a [usize],
    /// Index in `ptrs` of logical row 0.
    pub origin: usize,
}

impl<'a> RowView<'a> {
    /// Logical row `i` (may be negative, down to `-origin`). Panics when outside the pointer list.
    #[inline]
    pub fn row(&self, i: isize) -> &'a [u8] {
        let off = self.ptrs[(self.origin as isize + i) as usize];
        &self.data[off..off + self.stride]
    }
    /// C: `array + k`.
    #[inline]
    pub fn offset(&self, k: isize) -> RowView<'a> {
        RowView {
            origin: (self.origin as isize + k) as usize,
            ..*self
        }
    }
}

/// In-memory virtual coefficient-block array (C: `jvirt_barray_ptr` with no backing store, jmemnobs.c).
#[derive(Debug, Clone, Default)]
pub struct VirtBArray {
    pub blocks: Vec<Block>,
    pub blocksperrow: usize,
    pub rows: usize,
}

impl VirtBArray {
    /// Pre-zeroed (C: `request_virt_barray(pre_zero = TRUE)` + `realize_virt_arrays`). `None` on allocation failure.
    pub fn new(blocksperrow: usize, rows: usize) -> Option<VirtBArray> {
        let n = blocksperrow.checked_mul(rows)?;
        let mut blocks: Vec<Block> = Vec::new();
        blocks.try_reserve_exact(n).ok()?;
        blocks.resize(n, [0; 64]);
        Some(VirtBArray {
            blocks,
            blocksperrow,
            rows,
        })
    }
    /// The blocks of rows `start_row .. start_row + num_rows` (C: `access_virt_barray`). `None` when out of range
    /// (C: `ERREXIT(JERR_BAD_VIRTUAL_ACCESS)`).
    pub fn rows_mut(&mut self, start_row: usize, num_rows: usize) -> Option<&mut [Block]> {
        if start_row.checked_add(num_rows)? > self.rows {
            return None;
        }
        let w = self.blocksperrow;
        Some(&mut self.blocks[start_row * w..(start_row + num_rows) * w])
    }
    pub fn rows(&self, start_row: usize, num_rows: usize) -> Option<&[Block]> {
        if start_row.checked_add(num_rows)? > self.rows {
            return None;
        }
        let w = self.blocksperrow;
        Some(&self.blocks[start_row * w..(start_row + num_rows) * w])
    }
}

/// Mutable `JSAMPARRAY` over a [`SampArray`]'s bytes with an independent pointer list (what the IDCT / lossless
/// output stage writes into; C: `output_buf[ci] + k`).
pub struct RowViewMut<'a> {
    pub data: &'a mut [u8],
    pub stride: usize,
    pub ptrs: &'a [usize],
    pub origin: usize,
}

impl<'a> RowViewMut<'a> {
    /// Logical row `i` (may be negative down to `-origin`).
    #[inline]
    pub fn row_mut(&mut self, i: isize) -> &mut [u8] {
        let off = self.ptrs[(self.origin as isize + i) as usize];
        &mut self.data[off..off + self.stride]
    }
    /// C: `array + k`.
    #[inline]
    pub fn offset(self, k: isize) -> RowViewMut<'a> {
        RowViewMut {
            origin: (self.origin as isize + k) as usize,
            ..self
        }
    }
}
