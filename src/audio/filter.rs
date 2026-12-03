use anyhow::{Context, Result};
use ffmpeg_next::{self as av, filter, frame};

/// Returning EAGAIN is normal between input packets.
pub(crate) struct AudioFilter(filter::Graph);

pub(super) fn received(result: Result<(), av::Error>) -> Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(av::Error::Eof) => Ok(false),
        Err(av::Error::Other {
            errno: av::error::EAGAIN,
        }) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

impl AudioFilter {
    pub fn new(source: &str, effects: &str) -> Result<Self> {
        Self::with_inputs(&[("in", source)], effects)
    }

    pub fn with_inputs(sources: &[(&str, &str)], effects: &str) -> Result<Self> {
        let mut graph = filter::Graph::new();
        let input = filter::find("abuffer").context("FFmpeg lacks abuffer")?;
        let output = filter::find("abuffersink").context("FFmpeg lacks abuffersink")?;

        for &(name, args) in sources {
            graph.add(&input, name, args)?;
        }
        graph.add(&output, "out", "")?;

        let mut parser = graph.input("out", 0)?;
        for &(name, _) in sources {
            parser = parser.output(name, 0)?;
        }
        parser.parse(effects)?;
        graph.validate()?;

        Ok(Self(graph))
    }

    pub fn push(&mut self, audio: &frame::Audio) -> Result<()> {
        self.push_to("in", audio)
    }

    pub fn push_to(&mut self, name: &str, audio: &frame::Audio) -> Result<()> {
        Ok(self
            .0
            .get(name)
            .context("missing audio input")?
            .source()
            .add(audio)?)
    }

    pub fn finish(&mut self) -> Result<()> {
        self.finish_input("in")
    }

    pub fn finish_input(&mut self, name: &str) -> Result<()> {
        Ok(self
            .0
            .get(name)
            .context("missing audio input")?
            .source()
            .flush()?)
    }

    pub fn drain(&mut self, mut consume: impl FnMut(frame::Audio) -> Result<()>) -> Result<()> {
        let mut output = self.0.get("out").unwrap();

        loop {
            crate::cancel::check()?;
            let mut frame = frame::Audio::empty();
            if !received(output.sink().frame(&mut frame))? {
                return Ok(());
            }
            consume(frame)?;
        }
    }
}
