//! Ordered program source and byte locations shared by CLI and editor clients.

pub struct ProgramSource {
    text: String,
    ranges: Vec<[u32; 2]>,
}

impl ProgramSource {
    /// Join complete source files, inserting a newline at each boundary.
    pub fn join(parts: &[&str]) -> Result<Self, String> {
        let size = parts
            .iter()
            .try_fold(parts.len().saturating_sub(1), |size, part| {
                size.checked_add(part.len())
            })
            .filter(|&size| size < u32::MAX as usize)
            .ok_or("program source is too large")?;
        let mut text = String::with_capacity(size);
        let mut ranges = Vec::with_capacity(parts.len());
        for (i, part) in parts.iter().enumerate() {
            if i != 0 {
                text.push('\n');
            }
            let start = text.len() as u32;
            text.push_str(part);
            ranges.push([start, text.len() as u32]);
        }
        Ok(Self { text, ranges })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn range(&self, file: usize) -> Option<[u32; 2]> {
        self.ranges.get(file).copied()
    }

    /// The file owning a point, including its end position before the
    /// separator. Empty files have their own distinct insertion point.
    pub fn file_at(&self, offset: u32) -> Option<usize> {
        let file = self
            .ranges
            .partition_point(|range| range[0] <= offset)
            .checked_sub(1)?;
        (offset <= self.ranges[file][1] && self.text.is_char_boundary(offset as usize))
            .then_some(file)
    }

    /// Map a complete, UTF-8 aligned span. Spans crossing boundaries are
    /// rejected rather than silently attributed to another file.
    pub fn locate(&self, span: [u32; 2]) -> Option<(usize, [u32; 2])> {
        let file = self.file_at(span[0])?;
        let [start, end] = self.ranges[file];
        (span[0] <= span[1] && span[1] <= end && self.text.is_char_boundary(span[1] as usize))
            .then(|| (file, span.map(|at| at - start)))
    }
}

#[cfg(test)]
mod program_source_tests {
    use super::ProgramSource;

    #[test]
    fn program_source_locations() {
        let source = ProgramSource::join(&["ab", "c"]).unwrap();
        assert_eq!(source.text(), "ab\nc");
        assert_eq!(source.locate([3, 4]), Some((1, [0, 1])));
        assert_eq!(source.locate([2, 2]), Some((0, [2, 2])));
        assert_eq!(source.locate([1, 4]), None);
        assert_eq!(source.locate([4, 3]), None);
    }

    #[test]
    fn program_source_empty_and_utf8_parts() {
        let source = ProgramSource::join(&["", "é\r\n", ""]).unwrap();
        assert_eq!(source.text(), "\né\r\n\n");
        assert_eq!(source.locate([0, 0]), Some((0, [0, 0])));
        assert_eq!(source.locate([1, 3]), Some((1, [0, 2])));
        assert_eq!(source.locate([6, 6]), Some((2, [0, 0])));
        assert_eq!(source.locate([2, 3]), None);
        assert_eq!(source.locate([7, 7]), None);
    }
}
