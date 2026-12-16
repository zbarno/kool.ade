use crate::execution::{contract::ExecutionRequestV1, errors::ExecutionError};

impl super::super::ExecutionSession {
    pub(in crate::execution::session) async fn run_local_recipe_request<Check>(
        &self,
        request: ExecutionRequestV1,
        check_approval: Check,
    ) -> Result<super::super::ExecutionOutput, ExecutionError>
    where
        Check: FnMut() -> Result<(), ExecutionError>,
    {
        self.run_request_inner(request, false, check_approval)
            .await
            .map(|(output, _)| output)
    }
}
